//! Cliente MCP por HTTP («Streamable HTTP»): cada operación abre una sesión,
//! negocia, opera y la cierra. La respuesta puede venir como JSON o como un flujo
//! SSE; en ambos casos se lee hasta el mensaje con el id pedido y con un tope de tamaño.
//!
//! Solo se admiten URL que cumplan [`crate::is_remote_url`] (HTTPS, o `http` hacia
//! loopback), sin seguir redirecciones. El token, si existe, viaja únicamente en
//! `Authorization: Bearer` y se lee de `McpServerDefinition::secrets`, nunca de lo
//! persistido. Con `oauth_scopes`, el token se renueva antes de cada operación ([`super::oauth`]).
//! Los errores no copian cuerpos ni encabezados remotos.

use super::{Rpc, call_tool, initialize_session, list_tools, protocol_error};
use crate::{
    BEARER_SECRET, McpServerDefinition, ToolDescriptor, ToolOutcome, ToolTransport,
    TransportError as Error, is_remote_url, is_tool_name,
};
use reqwest::{Client, Response, header};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// Tope de bytes de una respuesta (JSON o flujo SSE acumulado).
const LIMIT: usize = 1024 * 1024;
const PROTOCOL_VERSION: &str = "2025-06-18";
const SESSION_HEADER: &str = "mcp-session-id";

/// Transporte HTTP sin estado compartido: cada operación abre una sesión propia.
pub struct McpHttp {
    client: Client,
    init: Duration,
    request: Duration,
}

impl Default for McpHttp {
    fn default() -> Self {
        Self::new()
    }
}

/// Una sesión HTTP ya dirigida a una URL; guarda el id de sesión que dé el servidor.
struct Session<'a> {
    client: &'a Client,
    url: &'a str,
    token: Option<&'a str>,
    session: Option<String>,
}

impl McpHttp {
    /// Plazos de 10 s para negociar y 60 s para operar, sin redirecciones.
    pub fn new() -> Self {
        Self::with_timeouts(Duration::from_secs(10), Duration::from_secs(60))
    }

    /// Fija plazos independientes; el de petición cubre todas las páginas juntas.
    pub fn with_timeouts(init: Duration, request: Duration) -> Self {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("boetos/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Self {
            client,
            init,
            request,
        }
    }

    /// Abre la sesión, negocia y ejecuta `op`; cierra la sesión al terminar (mejor esfuerzo).
    async fn run<R>(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
        op: impl AsyncFnOnce(&mut Session<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let url = server
            .url
            .as_deref()
            .filter(|url| is_remote_url(url))
            .ok_or_else(|| Error::Spawn("URL remota no admisible".into()))?;
        let fresh = if server.oauth_scopes.is_empty() {
            None
        } else {
            let token = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Error::Cancelled),
                token = super::oauth::access_token(server) => token,
            };
            Some(token.map_err(|reason| Error::Protocol(reason.into()))?)
        };
        let token = fresh.as_deref().or_else(|| {
            server
                .secrets
                .iter()
                .find(|(name, _)| name == BEARER_SECRET)
                .map(|(_, value)| value.as_str())
        });
        let mut session = Session {
            client: &self.client,
            url,
            token,
            session: None,
        };
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(Error::Cancelled),
            result = async {
                timeout(self.init, initialize_session(&mut session)).await.map_err(|_| Error::Timeout)??;
                timeout(self.request, op(&mut session)).await.map_err(|_| Error::Timeout)?
            } => result,
        };
        session.close().await;
        result
    }

    /// Como [`super::McpStdio::checked_read`], sobre HTTP.
    pub(crate) async fn checked_read(
        &self,
        server: &McpServerDefinition,
        uri: &str,
        cancel: &CancellationToken,
        authorize: impl AsyncFnOnce() -> bool,
    ) -> Result<ToolOutcome, Error> {
        self.run(server, cancel, async |session| {
            if !authorize().await || cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            super::read_resource(session, uri).await
        })
        .await
    }

    /// Comprueba el descriptor en la misma sesión que recibe los argumentos; el host
    /// revalida el permiso tras negociar y, si falla, no se envía `tools/call`.
    pub(crate) async fn checked_call(
        &self,
        server: &McpServerDefinition,
        expected: &ToolDescriptor,
        args: &Value,
        cancel: &CancellationToken,
        authorize: impl AsyncFnOnce(bool) -> bool,
    ) -> Result<ToolOutcome, Error> {
        self.run(server, cancel, async |session| {
            let matches = list_tools(session)
                .await?
                .iter()
                .any(|item| item == expected);
            if !authorize(matches).await || !matches || cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            call_tool(session, &expected.name, args).await
        })
        .await
    }
}

impl Session<'_> {
    /// Envía un mensaje JSON y devuelve la respuesta HTTP si el estado es de éxito.
    async fn post(&mut self, body: &Value) -> Result<Response, Error> {
        let mut request = self
            .client
            .post(self.url)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .header("mcp-protocol-version", PROTOCOL_VERSION)
            .json(body);
        if let Some(session) = &self.session {
            request = request.header(SESSION_HEADER, session);
        }
        if let Some(token) = self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .map_err(|_| Error::Protocol("no se pudo conectar con el servidor remoto".into()))?;
        if !response.status().is_success() {
            return Err(Error::Protocol(format!(
                "el servidor remoto respondió {}",
                response.status().as_u16()
            )));
        }
        if self.session.is_none()
            && let Some(id) = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty() && v.len() <= 256 && v.is_ascii())
        {
            self.session = Some(id.to_owned());
        }
        Ok(response)
    }

    /// Cierra la sesión del servidor si abrió una. No importa si falla.
    async fn close(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let mut request = self
            .client
            .delete(self.url)
            .header(SESSION_HEADER, session)
            .header("mcp-protocol-version", PROTOCOL_VERSION)
            .timeout(Duration::from_secs(2));
        if let Some(token) = self.token {
            request = request.bearer_auth(token);
        }
        let _ = request.send().await;
    }
}

impl Rpc for Session<'_> {
    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Error> {
        let body = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let mut response = self.post(&body).await?;
        let event_stream = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
        let mut buffer: Vec<u8> = Vec::new();
        loop {
            // Con SSE se intenta leer cada evento completo apenas llega; con JSON, al final.
            if event_stream && let Some(found) = take_matching_event(&mut buffer, id)? {
                return found;
            }
            match response
                .chunk()
                .await
                .map_err(|_| Error::Protocol("se cortó la respuesta del servidor remoto".into()))?
            {
                Some(chunk) => {
                    buffer.extend_from_slice(&chunk);
                    if buffer.len() > LIMIT {
                        return Err(protocol_error());
                    }
                }
                None => break,
            }
        }
        if event_stream {
            // Último evento sin línea en blanco final.
            buffer.extend_from_slice(b"\n\n");
            return take_matching_event(&mut buffer, id)?.unwrap_or_else(|| Err(protocol_error()));
        }
        let value: Value = serde_json::from_slice(&buffer).map_err(|_| protocol_error())?;
        match value {
            Value::Array(batch) => batch
                .iter()
                .find_map(|message| matching_message(message, id))
                .unwrap_or_else(|| Err(protocol_error())),
            message => matching_message(&message, id).unwrap_or_else(|| Err(protocol_error())),
        }
    }

    async fn notify(&mut self, method: &str) -> Result<(), Error> {
        self.post(&json!({"jsonrpc":"2.0","method":method}))
            .await
            .map(|_| ())
    }
}

/// Resultado o error de un mensaje JSON-RPC con ese id; `None` si es otro mensaje
/// (una notificación o una petición del servidor, que se ignoran).
fn matching_message(message: &Value, id: u64) -> Option<Result<Value, Error>> {
    if message["jsonrpc"] != "2.0" {
        return Some(Err(protocol_error()));
    }
    if message.get("method").is_some() || message["id"] != id {
        return None;
    }
    Some(match (message.get("result"), message.get("error")) {
        (Some(result), None) if result.is_object() => Ok(result.clone()),
        (None, Some(error)) => match (error["code"].as_i64(), error["message"].as_str()) {
            (Some(code), Some(text)) => Err(Error::Remote {
                code,
                message: text.chars().take(200).collect(),
            }),
            _ => Err(protocol_error()),
        },
        _ => Err(protocol_error()),
    })
}

/// Saca de `buffer` los eventos SSE completos y devuelve el primero cuyo mensaje responde a
/// `id`. Los eventos sin datos, los comentarios y los mensajes ajenos se descartan.
/// `Err` solo si un `data` no es JSON.
fn take_matching_event(
    buffer: &mut Vec<u8>,
    id: u64,
) -> Result<Option<Result<Value, Error>>, Error> {
    loop {
        let text = String::from_utf8_lossy(buffer).replace("\r\n", "\n");
        let Some(end) = text.find("\n\n") else {
            return Ok(None);
        };
        let event = text[..end].to_owned();
        let rest = text[end + 2..].to_owned();
        *buffer = rest.into_bytes();
        let data: Vec<&str> = event
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|line| line.strip_prefix(' ').unwrap_or(line))
            .collect();
        if data.is_empty() {
            continue;
        }
        let message: Value =
            serde_json::from_str(&data.join("\n")).map_err(|_| protocol_error())?;
        if let Some(found) = matching_message(&message, id) {
            return Ok(Some(found));
        }
    }
}

#[async_trait::async_trait]
impl ToolTransport for McpHttp {
    async fn list_tools(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, Error> {
        self.run(server, cancel, async |session| list_tools(session).await)
            .await
    }

    async fn call_tool(
        &self,
        server: &McpServerDefinition,
        tool: &str,
        arguments: &Value,
        cancel: &CancellationToken,
    ) -> Result<ToolOutcome, Error> {
        if !is_tool_name(tool) || !arguments.is_object() {
            return Err(protocol_error());
        }
        self.run(server, cancel, async |session| {
            call_tool(session, tool, arguments).await
        })
        .await
    }
}

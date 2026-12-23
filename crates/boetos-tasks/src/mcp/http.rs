//! Cliente MCP por HTTP («Streamable HTTP»): cada operación abre una sesión,
//! negocia, opera y la cierra. La respuesta puede venir como JSON o como un flujo
//! SSE; en ambos casos se lee hasta el mensaje con el id pedido y con un tope de tamaño.
//!
//! Solo se admiten URL que cumplan [`crate::is_remote_url`] (HTTPS, o `http` hacia
//! loopback), sin seguir redirecciones. El token, si existe, viaja únicamente en
//! `Authorization: Bearer` y se lee de `McpServerDefinition::secrets`, nunca de lo
//! persistido. Con `oauth_scopes`, el token se renueva antes de cada operación ([`super::oauth`]).
//! Los errores no copian cuerpos ni encabezados remotos.

use super::{
    DISCOVER_ID, MODERN, MODERN_ERRORS, Rpc, ServerInfo, call_tool, complete, initialize_session,
    list_tools, oauth::SESSION_ENDED, protocol_error, with_meta,
};
use crate::{
    BEARER_SECRET, McpServerDefinition, ToolDescriptor, ToolOutcome, ToolTransport,
    TransportError as Error, is_remote_url, is_tool_name, tools::Hidden,
};
use base64::{Engine, engine::general_purpose::STANDARD};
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
    /// El token salió de una sesión OAuth: un `401` significa que hay que volver a entrar.
    signed_in: bool,
    hidden: Hidden,
    session: Option<String>,
    modern: bool,
    info: ServerInfo,
    /// Cabeceras `Mcp-Param-*` de la llamada en curso (solo revisión moderna).
    params: Vec<(String, String)>,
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
            Some(token?)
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
            signed_in: fresh.is_some(),
            hidden: Hidden::new(server, fresh.as_deref()),
            session: None,
            modern: false,
            info: ServerInfo::default(),
            params: Vec::new(),
        };
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(Error::Cancelled),
            result = async {
                session.info = timeout(self.init, initialize_session(&mut session)).await.map_err(|_| Error::Timeout)??;
                timeout(self.request, op(&mut session)).await.map_err(|_| Error::Timeout)?
            } => result,
        };
        session.close().await;
        result
    }

    /// Como [`super::McpStdio::info`], sobre HTTP.
    pub(crate) async fn info(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<ServerInfo, Error> {
        self.run(server, cancel, async |session| Ok(session.info.clone()))
            .await
    }

    /// Como [`super::McpStdio::skill_request`], sobre HTTP.
    pub(crate) async fn skill_request(
        &self,
        server: &McpServerDefinition,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, Error> {
        self.run(server, cancel, async |session| {
            if !session.info.skills {
                return Err(Error::Protocol("el servidor no publica skills".into()));
            }
            session.rpc(20, method, params).await
        })
        .await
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
            if session.modern {
                session.params = param_headers(&expected.input_schema, args);
            }
            call_tool(session, &expected.name, args).await
        })
        .await
    }
}

impl Session<'_> {
    /// El error de un estado HTTP que no es de éxito.
    fn refused(&self, status: u16) -> Error {
        if status == 401 && self.signed_in {
            Error::SignIn(SESSION_ENDED)
        } else {
            Error::Protocol(format!("el servidor remoto respondió {status}"))
        }
    }

    /// Envía un mensaje JSON y devuelve la respuesta HTTP si el estado es de éxito.
    async fn post(&mut self, body: &Value) -> Result<Response, Error> {
        let response = self.send(body).await?;
        if !response.status().is_success() {
            return Err(self.refused(response.status().as_u16()));
        }
        Ok(response)
    }

    /// Como [`Session::post`], sin juzgar el estado HTTP.
    async fn send(&mut self, body: &Value) -> Result<Response, Error> {
        let version = if self.modern || body["id"] == DISCOVER_ID {
            MODERN
        } else {
            PROTOCOL_VERSION
        };
        let mut request = self
            .client
            .post(self.url)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .header("mcp-protocol-version", version)
            .json(body);
        if version == MODERN
            && let Some(method) = body["method"].as_str()
        {
            request = request.header("mcp-method", method);
            let name = body["params"]["name"]
                .as_str()
                .or_else(|| body["params"]["uri"].as_str());
            if let Some(name) = name {
                request = request.header("mcp-name", header_value(name));
            }
            for (name, value) in &self.params {
                request = request.header(format!("mcp-param-{name}"), value);
            }
        }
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
        let params = if self.modern {
            with_meta(params)
        } else {
            params
        };
        let body = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let response = self.post(&body).await?;
        let modern = self.modern;
        let result = self.hidden.reply(read_reply(response, id).await)?;
        if modern { complete(result) } else { Ok(result) }
    }

    async fn notify(&mut self, method: &str) -> Result<(), Error> {
        self.post(&json!({"jsonrpc":"2.0","method":method}))
            .await
            .map(|_| ())
    }

    async fn discover(&mut self) -> Result<Option<Value>, Error> {
        let body = json!({"jsonrpc":"2.0","id":DISCOVER_ID,"method":"server/discover",
                          "params": with_meta(json!({}))});
        let response = self.send(&body).await?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 || status >= 500 {
            return Err(self.refused(status));
        }
        match self.hidden.reply(read_reply(response, DISCOVER_ID).await) {
            Ok(result) if status == 200 => {
                self.modern = true;
                Ok(Some(result))
            }
            Err(Error::Remote { code, message }) if MODERN_ERRORS.contains(&code) => {
                Err(Error::Remote { code, message })
            }
            // Cualquier otra respuesta: es un servidor anterior, sin la sesión de la sonda.
            _ => {
                self.session = None;
                Ok(None)
            }
        }
    }
}

/// Lee la respuesta (JSON o flujo SSE) hasta el mensaje con ese id, con tope de tamaño.
async fn read_reply(mut response: Response, id: u64) -> Result<Value, Error> {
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

/// Valor de cabecera: tal cual si es ASCII visible; si no, en el formato Base64 del protocolo.
fn header_value(value: &str) -> String {
    let plain = !value.is_empty()
        && value.trim() == value
        && value.bytes().all(|b| (0x20..=0x7e).contains(&b))
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if plain {
        value.to_owned()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(value))
    }
}

/// Argumentos que el esquema pide repetir como cabeceras (`x-mcp-header`). Las anotaciones con
/// un nombre que no sirve para una cabecera se ignoran.
fn param_headers(schema: &Value, args: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (key, property) in schema["properties"].as_object().into_iter().flatten() {
        let Some(value) = args.get(key) else {
            continue;
        };
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) if n.is_i64() => n.to_string(),
            Value::Object(_) => {
                found.extend(param_headers(property, value));
                continue;
            }
            _ => continue,
        };
        if let Some(name) = property["x-mcp-header"].as_str().filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        }) {
            found.push((name.to_owned(), header_value(&text)));
        }
    }
    found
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotated_arguments_travel_as_headers() {
        let schema = json!({"properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "filter": {"properties": {"max": {"type": "integer", "x-mcp-header": "Max"}}},
            "mala": {"type": "string", "x-mcp-header": "con espacio"},
            "libre": {"type": "string"},
        }});
        let args = json!({"region": "año", "filter": {"max": 5}, "mala": "x", "libre": "y"});
        let mut headers = param_headers(&schema, &args);
        headers.sort();
        assert_eq!(
            headers,
            [
                ("Max".to_owned(), "5".to_owned()),
                ("Region".to_owned(), "=?base64?YcOxbw==?=".to_owned()),
            ]
        );
    }
}

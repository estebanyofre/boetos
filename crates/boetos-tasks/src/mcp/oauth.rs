//! Inicio de sesión OAuth 2.0 para servidores MCP remotos (código de autorización con PKCE y
//! vuelta a `127.0.0.1`), con el cliente que la persona registró en el proveedor.
//!
//! El servidor de autorización se descubre desde los metadatos del recurso (RFC 9728) y sus
//! direcciones desde los metadatos del emisor (RFC 8414 u OpenID). La página de inicio de
//! sesión tiene que estar en el dominio del emisor, que es el que la persona ve en el navegador.
//! No hay registro dinámico de clientes.
//!
//! Este módulo no guarda nada ni abre el navegador: devuelve la sesión serializada y el
//! anfitrión la guarda como un secreto más. Los errores nunca copian cuerpos ni secretos.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, header};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{McpServerDefinition, OAUTH_SECRETS, TransportError as Error, is_remote_url};

/// Cuánto se espera a que la persona termine de iniciar sesión en el navegador.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY: usize = 256 * 1024;
const CALLBACK_PATH: &str = "/callback";

/// Por qué no se pudo iniciar o renovar la sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    /// El servidor no publica un inicio de sesión utilizable.
    #[error("el servidor no publica un inicio de sesión que Boetos pueda usar")]
    Discovery,
    /// No se pudo abrir el navegador ni el puerto local.
    #[error("no se pudo abrir el navegador")]
    Browser,
    /// La persona rechazó, canceló o no terminó a tiempo.
    #[error("el inicio de sesión no se completó")]
    Denied,
    /// El proveedor rechazó el canje: casi siempre el Client ID o el Client Secret.
    #[error("el proveedor rechazó el canje; revisá el Client ID y el Client Secret")]
    Exchange,
    /// No se concedieron todos los permisos pedidos, o no hay token para renovar.
    #[error("no se concedieron los permisos necesarios para mantener la sesión")]
    Incomplete,
}

/// Lo que se conserva entre llamadas. Es un secreto: vive en el almacén del sistema.
#[derive(Serialize, Deserialize)]
struct Stored {
    token_endpoint: String,
    refresh_token: String,
}

struct Server {
    authorize: Url,
    token: String,
}

fn client() -> Result<Client, SignInError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HTTP_TIMEOUT)
        .user_agent(concat!("boetos/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| SignInError::Discovery)
}

async fn json(response: reqwest::Result<reqwest::Response>) -> Option<(u16, Value)> {
    let mut response = response.ok()?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_BODY {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some((status, serde_json::from_slice(&body).ok()?))
}

async fn metadata(http: &Client, url: &str) -> Option<Value> {
    if !is_remote_url(url) {
        return None;
    }
    let (status, value) = json(http.get(url).send().await).await?;
    (status == 200).then_some(value)
}

/// `https://host/ruta` + nombre → `https://host/.well-known/nombre/ruta`.
fn well_known(url: &Url, name: &str) -> String {
    let path = url.path().trim_end_matches('/');
    format!(
        "{}/.well-known/{name}{path}",
        url.origin().ascii_serialization()
    )
}

async fn discover(http: &Client, resource: &str) -> Option<Server> {
    let resource = Url::parse(resource).ok()?;
    let protected = metadata(http, &well_known(&resource, "oauth-protected-resource")).await?;
    let listed = protected["authorization_servers"][0].as_str()?;
    let issuer = Url::parse(listed).ok()?;
    let openid = format!(
        "{}/.well-known/openid-configuration",
        listed.trim_end_matches('/')
    );
    let found = match metadata(http, &well_known(&issuer, "oauth-authorization-server")).await {
        Some(value) => value,
        None => metadata(http, &openid).await?,
    };
    if found["issuer"].as_str()?.trim_end_matches('/') != listed.trim_end_matches('/') {
        return None;
    }
    let authorize = Url::parse(found["authorization_endpoint"].as_str()?).ok()?;
    let token = found["token_endpoint"].as_str()?.to_owned();
    (authorize.origin() == issuer.origin()
        && is_remote_url(authorize.as_str())
        && is_remote_url(&token))
    .then_some(Server { authorize, token })
}

async fn post_form(http: &Client, url: &str, form: &[(&str, &str)]) -> Option<(u16, Value)> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let request = http
        .post(url)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json")
        .body(body);
    json(request.send().await).await
}

fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Atiende el loopback hasta que llegue la vuelta con el `state` propio; ignora lo demás.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, SignInError> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|_| SignInError::Browser)?;
        let mut buffer = vec![0u8; 16 * 1024];
        let mut used = 0;
        while used < buffer.len() && !buffer[..used].contains(&b'\n') {
            match timeout(Duration::from_secs(5), stream.read(&mut buffer[used..])).await {
                Ok(Ok(n)) if n > 0 => used += n,
                _ => break,
            }
        }
        let request = String::from_utf8_lossy(&buffer[..used]).into_owned();
        let url = request
            .strip_prefix("GET ")
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|target| Url::parse(&format!("http://127.0.0.1{target}")).ok());
        let query = |name: &str| {
            url.as_ref()?
                .query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        let ours = url.as_ref().is_some_and(|u| u.path() == CALLBACK_PATH)
            && query("state").as_deref() == Some(state);
        let code = query("code").filter(|_| ours);
        let message = match (&code, ours) {
            (Some(_), _) => "Listo: ya podés volver a Boetos.",
            (None, true) => "No se completó el inicio de sesión. Volvé a Boetos.",
            (None, false) => "",
        };
        let status = if ours { "200 OK" } else { "404 Not Found" };
        let body = format!("<!doctype html><meta charset=utf-8><title>Boetos</title><p>{message}");
        let _ = stream
            .write_all(
                format!(
                    "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await;
        let _ = stream.shutdown().await;
        if ours {
            return code.ok_or(SignInError::Denied);
        }
    }
}

/// Inicia sesión en el servidor remoto `resource` y devuelve la sesión a guardar.
///
/// `open` recibe la dirección que hay que mostrar en el navegador y devuelve `false` si no
/// pudo abrirla. Espera como máximo [`SIGN_IN_TIMEOUT`]; `cancel` lo interrumpe.
///
/// # Errores
/// Ver [`SignInError`]. Ninguno deja una sesión a medias.
pub async fn sign_in(
    resource: &str,
    scopes: &[String],
    client_id: &str,
    client_secret: &str,
    open: impl FnOnce(&str) -> bool,
    cancel: &CancellationToken,
) -> Result<String, SignInError> {
    let http = client()?;
    let server = discover(&http, resource)
        .await
        .ok_or(SignInError::Discovery)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| SignInError::Browser)?;
    let port = listener
        .local_addr()
        .map_err(|_| SignInError::Browser)?
        .port();
    let redirect = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
    let verifier = format!("{}{}", random(), random());
    let state = random();
    let scope = scopes.join(" ");
    let mut url = server.authorize.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("scope", &scope)
        .append_pair("state", &state)
        .append_pair(
            "code_challenge",
            &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        )
        .append_pair("code_challenge_method", "S256")
        .append_pair("resource", resource)
        // Google solo entrega el token de renovación si se piden las dos.
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");
    if !open(url.as_str()) {
        return Err(SignInError::Browser);
    }
    let code = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(SignInError::Denied),
        result = timeout(SIGN_IN_TIMEOUT, wait_for_code(&listener, &state)) => {
            result.map_err(|_| SignInError::Denied)??
        }
    };
    let (status, reply) = post_form(
        &http,
        &server.token,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code_verifier", &verifier),
        ],
    )
    .await
    .ok_or(SignInError::Exchange)?;
    if status != 200 {
        return Err(SignInError::Exchange);
    }
    // Sin `scope` en la respuesta, se concedió lo pedido.
    let granted = reply["scope"].as_str().unwrap_or(&scope);
    if !scopes
        .iter()
        .all(|wanted| granted.split_whitespace().any(|g| g == wanted))
    {
        return Err(SignInError::Incomplete);
    }
    let refresh_token = reply["refresh_token"]
        .as_str()
        .ok_or(SignInError::Incomplete)?
        .to_owned();
    serde_json::to_string(&Stored {
        token_endpoint: server.token,
        refresh_token,
    })
    .map_err(|_| SignInError::Exchange)
}

/// La sesión guardada ya no sirve.
pub(crate) const SESSION_ENDED: &str =
    "la sesión venció o se revocó: hay que iniciar sesión otra vez";

/// Canjea la sesión guardada por un token de acceso para una operación.
///
/// # Errores
/// Textos aptos para el registro. `SignIn` si la persona tiene que iniciar sesión; `Protocol`
/// si falló la conexión y puede andar más tarde. Nunca abre el navegador.
pub(crate) async fn access_token(definition: &McpServerDefinition) -> Result<String, Error> {
    let failed = |reason: &str| Error::Protocol(reason.into());
    let secret = |name: &str| {
        definition
            .secrets
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    };
    let [id, secret_name, session] = OAUTH_SECRETS;
    let stored: Stored = secret(session)
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or(Error::SignIn("falta iniciar sesión en el servidor"))?;
    let (Some(client_id), Some(client_secret)) = (secret(id), secret(secret_name)) else {
        return Err(failed("faltan las claves del cliente OAuth"));
    };
    if !is_remote_url(&stored.token_endpoint) {
        return Err(Error::SignIn("la sesión guardada no es válida"));
    }
    let http = client().map_err(|_| failed("no se pudo preparar la conexión"))?;
    let (status, reply) = post_form(
        &http,
        &stored.token_endpoint,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &stored.refresh_token),
            ("client_id", client_id),
            ("client_secret", client_secret),
        ],
    )
    .await
    .ok_or_else(|| failed("no se pudo renovar la sesión"))?;
    if reply["error"] == "invalid_grant" {
        return Err(Error::SignIn(SESSION_ENDED));
    }
    reply["access_token"]
        .as_str()
        .filter(|_| status == 200)
        .map(str::to_owned)
        .ok_or_else(|| failed("no se pudo renovar la sesión"))
}

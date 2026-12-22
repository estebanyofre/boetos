//! Sign in with ChatGPT: usar los modelos de OpenAI con el plan de la cuenta de ChatGPT.
//!
//! Flujo de aplicación de escritorio de código abierto (OAuth 2.0 con PKCE y registro dinámico
//! del cliente): la primera vez se envía `dynamic_agent_client` y OpenAI devuelve un client ID
//! propio de esa cuenta, que se reutiliza después. La persona inicia sesión en el sitio de
//! OpenAI, el navegador vuelve a `127.0.0.1` y la app nunca ve la contraseña.
//!
//! Este módulo no guarda nada ni abre el navegador: devuelve la sesión y el host la guarda en el
//! almacén de credenciales del sistema. No usa Tauri ni SQLite.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::{rsa::PublicKeyComponents, signature::RSA_PKCS1_2048_8192_SHA256};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::models::client;

/// Cuánto se espera a que la persona termine de iniciar sesión en el navegador.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
/// Margen: un token que vence en menos de esto se renueva antes de usarlo.
pub const REFRESH_MARGIN_SECS: u64 = 60;
/// Permiso sin el que no se puede enviar ningún pedido con el plan.
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
/// Página donde la persona ve y limita el consumo de cada app.
pub const USAGE_URL: &str = "https://chatgpt.com/settings/usage";

const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// API a la que dan acceso los tokens.
const RESOURCE: &str = "https://api.openai.com/v1";
/// Cliente de entrada del primer registro; nunca se guarda ni se usa para canjear.
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
const AGENT_NAME: &str = "Boetos";
const CALLBACK_PATH: &str = "/auth/callback";
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_URL_BYTES: usize = 2000;
/// Tolerancia de reloj al comprobar el vencimiento del ID token.
const CLOCK_SKEW_SECS: u64 = 60;

/// Direcciones del servicio de identidad. Solo las pruebas usan otras que [`Endpoints::openai`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// Emisor esperado en el ID token.
    pub issuer: String,
    /// Página de inicio de sesión.
    pub authorize: String,
    /// Canje y renovación de tokens.
    pub token: String,
    /// Revocación de la sesión renovable.
    pub revoke: String,
    /// Claves públicas con las que se firman los ID token.
    pub jwks: String,
}

impl Endpoints {
    /// Las direcciones publicadas en `auth.openai.com/.well-known/openid-configuration`.
    pub fn openai() -> Self {
        Self {
            issuer: "https://auth.openai.com".into(),
            authorize: "https://auth.openai.com/api/accounts/authorize".into(),
            token: "https://auth.openai.com/api/accounts/oauth/token".into(),
            revoke: "https://auth.openai.com/api/accounts/oauth/revoke".into(),
            jwks: "https://auth.openai.com/.well-known/jwks.json".into(),
        }
    }
}

/// Por qué falló el inicio de sesión o la renovación. No contiene cuerpos remotos ni secretos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OAuthError {
    /// La persona canceló, se agotó el tiempo o rechazó el acceso.
    #[error("el inicio de sesión no se completó")]
    Denied,
    /// El `state` o el emisor de la vuelta no coinciden: se descarta.
    #[error("la respuesta no corresponde a este inicio de sesión")]
    StateMismatch,
    /// No se pudo hablar con OpenAI o su respuesta no se entendió.
    #[error("no se pudo completar el intercambio con OpenAI")]
    Exchange,
    /// El ID token no se pudo verificar.
    #[error("la identidad recibida no es válida")]
    InvalidIdToken,
    /// Se volvió de una cuenta distinta de la que se estaba reingresando.
    #[error("se inició sesión con otra cuenta")]
    OtherAccount,
    /// El token de renovación ya no sirve: hay que iniciar sesión otra vez.
    #[error("la sesión terminó")]
    SessionEnded,
    /// Se canceló desde la app.
    #[error("cancelado")]
    Cancelled,
}

/// Tokens de una sesión. No implementa `Debug` con contenido para no filtrarlos.
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Tokens {
    /// Se envía como `Authorization: Bearer` a la API de OpenAI.
    pub access_token: String,
    /// Para renovar sin iniciar sesión; cambia en cada renovación.
    pub refresh_token: Option<String>,
    /// Último ID token; sirve de pista al volver a iniciar sesión.
    pub id_token: String,
    /// Permisos concedidos.
    pub scopes: Vec<String>,
    /// Segundos Unix en que vence el token de acceso.
    pub expires_at: u64,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("scopes", &self.scopes)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    /// `true` si vence dentro del margen de renovación.
    pub fn is_stale(&self, now: u64) -> bool {
        self.expires_at <= now + REFRESH_MARGIN_SECS
    }

    /// `true` si la persona permitió usar su plan.
    pub fn plan_granted(&self) -> bool {
        self.scopes.iter().any(|s| s == PLAN_SCOPE)
    }
}

/// Identidad verificada por el ID token.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Identity {
    /// Identificador estable de la cuenta.
    pub subject: String,
    /// Correo, para que la persona reconozca la cuenta.
    pub email: Option<String>,
}

/// Cuenta registrada antes: con ella se reingresa sin crear otro cliente.
#[derive(Clone, Debug)]
pub struct Registration {
    /// Client ID que OpenAI emitió para esa cuenta.
    pub client_id: String,
    /// `sub` verificado; la vuelta tiene que ser de la misma cuenta.
    pub subject: String,
    /// Correo para preseleccionar la cuenta.
    pub email: Option<String>,
    /// ID token conservado; se omite tras cerrar sesión.
    pub id_token_hint: Option<String>,
    /// La sesión no tiene permiso para usar el plan: hay que volver a preguntarlo, porque un
    /// reingreso corriente no muestra la pantalla de permisos.
    pub ask_consent: bool,
}

/// Un intento de inicio de sesión en curso, con sus valores de un solo uso.
pub struct Attempt {
    /// Página que hay que abrir en el navegador. Puede llevar el ID token: no registrarla.
    pub url: Url,
    redirect: String,
    verifier: String,
    state: String,
    nonce: String,
    registration: Option<Registration>,
}

/// Lo que trae la vuelta del navegador.
#[derive(Debug, PartialEq, Eq)]
pub struct Callback {
    /// Código de un solo uso.
    pub code: String,
    /// Client ID emitido (siempre en el primer registro).
    pub client_id: Option<String>,
}

/// Resultado de un inicio de sesión verificado.
#[derive(Debug)]
pub struct Session {
    /// Client ID que hay que guardar y reutilizar.
    pub client_id: String,
    /// Cuenta verificada.
    pub identity: Identity,
    /// Tokens; puede faltar el permiso del plan (ver [`Tokens::plan_granted`]).
    pub tokens: Tokens,
}

/// Segundos Unix actuales.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Identificador opaco de esta instalación (`ext_agent_host_id`); se genera una vez y se guarda.
pub fn new_host_id() -> String {
    format!("urn:uuid:{}", uuid::Uuid::new_v4())
}

/// Valor aleatorio para `state`, `nonce` y el verificador PKCE.
fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Abre un puerto efímero solo en el loopback para recibir la vuelta del navegador.
/// Devuelve el oyente y su puerto; `Denied` si no se pudo abrir.
pub async fn bind_loopback() -> Result<(TcpListener, u16), OAuthError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| OAuthError::Denied)?;
    let port = listener
        .local_addr()
        .map_err(|_| OAuthError::Denied)?
        .port();
    Ok((listener, port))
}

/// Prepara un intento para el puerto ya abierto. Sin `registration` registra la app en la cuenta
/// que la persona elija; con ella reingresa a esa cuenta.
///
/// # Errores
/// `Exchange` si la dirección de inicio de sesión no es una URL.
pub fn begin(
    endpoints: &Endpoints,
    host_id: &str,
    registration: Option<Registration>,
    port: u16,
) -> Result<Attempt, OAuthError> {
    let redirect = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
    let verifier = format!("{}{}", random(), random());
    let (state, nonce) = (random(), random());
    let mut url = Url::parse(&endpoints.authorize).map_err(|_| OAuthError::Exchange)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &redirect)
            .append_pair("scope", SCOPES)
            .append_pair("resource", RESOURCE)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge(&verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("ext_agent_host_id", host_id);
        match &registration {
            None => {
                query
                    .append_pair("client_id", DYNAMIC_CLIENT)
                    .append_pair("agent_name_hint", AGENT_NAME);
            }
            Some(known) => {
                query.append_pair("client_id", &known.client_id);
                if let Some(email) = &known.email {
                    query.append_pair("login_hint", email);
                }
                if known.ask_consent {
                    query.append_pair("prompt", "consent");
                }
            }
        }
    }
    // La pista evita elegir cuenta, pero es opcional: si la URL dejara de caber en lo que
    // Windows entrega al navegador, se omite.
    if let Some(hint) = registration.as_ref().and_then(|k| k.id_token_hint.as_ref())
        && url.as_str().len() + hint.len() < MAX_URL_BYTES
    {
        url.query_pairs_mut().append_pair("id_token_hint", hint);
    }
    Ok(Attempt {
        url,
        redirect,
        verifier,
        state,
        nonce,
        registration,
    })
}

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Boetos</title>\
<body style=\"font:16px system-ui;background:#0f2530;color:#eafffb;display:grid;place-items:center;height:100vh;margin:0\">\
<p>{}</p>";

/// Escucha en `listener` hasta recibir la vuelta del navegador.
///
/// Atiende conexiones una a una; ignora las que no son el `GET` de vuelta (por ejemplo el
/// favicon).
///
/// # Errores
/// `StateMismatch` si el `state` o el emisor no coinciden, `Denied` si OpenAI devolvió un error o
/// se agotó `timeout`, y `Cancelled`.
pub async fn wait_for_callback(
    listener: &TcpListener,
    endpoints: &Endpoints,
    attempt: &Attempt,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<Callback, OAuthError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let (mut stream, _) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OAuthError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => return Err(OAuthError::Denied),
            accepted = listener.accept() => accepted.map_err(|_| OAuthError::Denied)?,
        };
        let mut buffer = vec![0u8; 16 * 1024];
        let mut used = 0;
        // La línea de pedido puede llegar en varios tramos.
        while used < buffer.len() && !buffer[..used].contains(&b'\n') {
            match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer[used..]))
                .await
            {
                Ok(Ok(n)) if n > 0 => used += n,
                _ => break,
            }
        }
        let request = String::from_utf8_lossy(&buffer[..used]).into_owned();
        let parsed = request
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("GET "))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|t| Url::parse(&format!("http://127.0.0.1{t}")).ok())
            .filter(|url| url.path() == CALLBACK_PATH);
        let Some(url) = parsed else {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
            continue;
        };
        let query = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
                .filter(|v| !v.is_empty())
        };
        let foreign = query("state").as_deref() != Some(attempt.state.as_str())
            || query("iss").is_some_and(|iss| iss != endpoints.issuer);
        let outcome = if foreign {
            Err(OAuthError::StateMismatch)
        } else if query("error").is_some() {
            Err(OAuthError::Denied)
        } else {
            query("code")
                .map(|code| Callback {
                    code,
                    client_id: query("client_id"),
                })
                .ok_or(OAuthError::Denied)
        };
        let message = if outcome.is_ok() {
            "Listo: ya podés volver a Boetos."
        } else {
            "No se pudo completar el inicio de sesión. Volvé a Boetos e intentá de nuevo."
        };
        let body = PAGE.replace("{}", message);
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
        return outcome;
    }
}

/// Envía un formulario y devuelve el estado y el cuerpo (acotado).
async fn post_form(url: &str, form: &[(&str, &str)]) -> Option<(u16, Vec<u8>)> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let response = client(TIMEOUT)
        .ok()?
        .post(url)
        .timeout(TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body)
        .send()
        .await
        .ok()?;
    let status = response.status().as_u16();
    Some((status, bounded(response).await?))
}

async fn bounded(mut response: reqwest::Response) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

fn parse_tokens(body: &[u8]) -> Option<TokenResponse> {
    let tokens: TokenResponse = serde_json::from_slice(body).ok()?;
    let usable = !tokens.access_token.is_empty()
        && !tokens
            .access_token
            .chars()
            .any(|c| c.is_whitespace() || c.is_control());
    usable.then_some(tokens)
}

fn scopes(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// Verifica la vuelta, canjea el código y valida el ID token.
///
/// # Errores
/// `Exchange` si falta el client ID emitido, llega uno distinto o el canje falla;
/// `InvalidIdToken` si la firma, el emisor, la audiencia, el vencimiento o el `nonce` no valen;
/// `OtherAccount` si al reingresar volvió otra cuenta.
pub async fn complete(
    endpoints: &Endpoints,
    attempt: &Attempt,
    callback: Callback,
) -> Result<Session, OAuthError> {
    let client_id = match (&attempt.registration, callback.client_id) {
        (None, Some(issued)) if issued != DYNAMIC_CLIENT => issued,
        (Some(known), issued) if issued.as_ref().is_none_or(|id| *id == known.client_id) => {
            known.client_id.clone()
        }
        _ => return Err(OAuthError::Exchange),
    };
    let (status, body) = post_form(
        &endpoints.token,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", &callback.code),
            ("code_verifier", &attempt.verifier),
            ("redirect_uri", &attempt.redirect),
            ("resource", RESOURCE),
        ],
    )
    .await
    .ok_or(OAuthError::Exchange)?;
    if status != 200 {
        return Err(OAuthError::Exchange);
    }
    let response = parse_tokens(&body).ok_or(OAuthError::Exchange)?;
    let id_token = response.id_token.ok_or(OAuthError::InvalidIdToken)?;
    let keys = fetch_keys(&endpoints.jwks).await?;
    let identity = verify_id_token(
        &keys,
        &id_token,
        &endpoints.issuer,
        &client_id,
        &attempt.nonce,
    )?;
    if attempt
        .registration
        .as_ref()
        .is_some_and(|known| known.subject != identity.subject)
    {
        return Err(OAuthError::OtherAccount);
    }
    Ok(Session {
        client_id,
        identity,
        tokens: Tokens {
            access_token: response.access_token,
            refresh_token: response.refresh_token,
            id_token,
            scopes: scopes(response.scope.as_deref().unwrap_or_default()),
            expires_at: now_secs() + response.expires_in.unwrap_or(3600),
        },
    })
}

async fn fetch_keys(url: &str) -> Result<Value, OAuthError> {
    let response = client(TIMEOUT)
        .map_err(|_| OAuthError::Exchange)?
        .get(url)
        .timeout(TIMEOUT)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| OAuthError::Exchange)?;
    if !response.status().is_success() {
        return Err(OAuthError::Exchange);
    }
    let body = bounded(response).await.ok_or(OAuthError::Exchange)?;
    serde_json::from_slice(&body).map_err(|_| OAuthError::Exchange)
}

/// Comprueba un ID token RS256 contra las claves publicadas.
fn verify_id_token(
    keys: &Value,
    token: &str,
    issuer: &str,
    client_id: &str,
    nonce: &str,
) -> Result<Identity, OAuthError> {
    const BAD: OAuthError = OAuthError::InvalidIdToken;
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| BAD);
    let json = |part: &str| serde_json::from_slice::<Value>(&decode(part)?).map_err(|_| BAD);
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(BAD);
    };
    let head = json(header)?;
    if head["alg"] != "RS256" {
        return Err(BAD);
    }
    let key = keys["keys"]
        .as_array()
        .ok_or(BAD)?
        .iter()
        .find(|key| key["kty"] == "RSA" && key["kid"] == head["kid"])
        .ok_or(BAD)?;
    let n = decode(key["n"].as_str().ok_or(BAD)?)?;
    let e = decode(key["e"].as_str().ok_or(BAD)?)?;
    PublicKeyComponents { n, e }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            format!("{header}.{payload}").as_bytes(),
            &decode(signature)?,
        )
        .map_err(|_| BAD)?;
    let claims = json(payload)?;
    let audience_ok = match &claims["aud"] {
        Value::String(aud) => aud == client_id,
        Value::Array(list) => list.iter().any(|aud| aud == client_id),
        _ => false,
    };
    let alive = claims["exp"]
        .as_u64()
        .is_some_and(|exp| exp + CLOCK_SKEW_SECS > now_secs());
    if claims["iss"] != issuer || !audience_ok || !alive || claims["nonce"] != nonce {
        return Err(BAD);
    }
    Ok(Identity {
        subject: claims["sub"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(BAD)?
            .to_owned(),
        email: claims["email"].as_str().map(str::to_owned),
    })
}

/// Códigos con los que el token de renovación deja de servir.
const ENDED: [&str; 6] = [
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

/// Renueva el token de acceso. El token de renovación rota: hay que guardar el resultado y no
/// llamar dos veces a la vez con el mismo.
///
/// # Errores
/// `SessionEnded` si el token de renovación ya no sirve; `Exchange` ante un fallo pasajero.
pub async fn refresh(
    endpoints: &Endpoints,
    client_id: &str,
    tokens: &Tokens,
) -> Result<Tokens, OAuthError> {
    let current = tokens
        .refresh_token
        .as_deref()
        .ok_or(OAuthError::SessionEnded)?;
    let (status, body) = post_form(
        &endpoints.token,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", current),
            ("resource", RESOURCE),
        ],
    )
    .await
    .ok_or(OAuthError::Exchange)?;
    if status != 200 {
        let json: Value = serde_json::from_slice(&body).unwrap_or_default();
        let code = json["error"]
            .as_str()
            .or_else(|| json["error"]["code"].as_str())
            .or_else(|| json["code"].as_str());
        return Err(if code.is_some_and(|c| ENDED.contains(&c)) {
            OAuthError::SessionEnded
        } else {
            OAuthError::Exchange
        });
    }
    let response = parse_tokens(&body).ok_or(OAuthError::Exchange)?;
    Ok(Tokens {
        access_token: response.access_token,
        refresh_token: response
            .refresh_token
            .or_else(|| tokens.refresh_token.clone()),
        id_token: response.id_token.unwrap_or_else(|| tokens.id_token.clone()),
        scopes: response
            .scope
            .as_deref()
            .map_or_else(|| tokens.scopes.clone(), scopes),
        expires_at: now_secs() + response.expires_in.unwrap_or(3600),
    })
}

/// Termina la sesión renovable en OpenAI, con reintentos ante fallos de red o `5xx`.
/// Devuelve `true` solo si quedó confirmado.
pub async fn revoke(endpoints: &Endpoints, client_id: &str, refresh_token: &str) -> bool {
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(300 * attempt)).await;
        }
        let sent = post_form(
            &endpoints.revoke,
            &[
                ("token", refresh_token),
                ("token_type_hint", "refresh_token"),
                ("client_id", client_id),
            ],
        )
        .await;
        match sent {
            Some((200, _)) => return true,
            Some((status, _)) if status < 500 => return false,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests;

//! Inicio de sesión OAuth 2.0 con PKCE para usar un modelo con la cuenta de una plataforma.
//!
//! Flujo de aplicación de escritorio (RFC 8252): se abre el navegador en la página de la
//! plataforma, la persona inicia sesión allí y el navegador vuelve a `127.0.0.1` en un puerto
//! efímero con un código de un solo uso, que se canjea por un token de acceso (y, si la
//! plataforma lo entrega, uno de renovación). La app nunca ve la contraseña.
//!
//! Este módulo no guarda nada ni abre el navegador: devuelve los tokens y el host los guarda
//! en el almacén de credenciales del sistema. No usa Tauri ni SQLite.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_util::sync::CancellationToken;
use url::Url;

/// Cuánto se espera a que la persona termine de iniciar sesión en el navegador.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
/// Margen: un token que vence en menos de esto se renueva antes de usarlo.
pub const REFRESH_MARGIN_SECS: u64 = 60;

/// Por qué falló el inicio de sesión o la renovación. No contiene cuerpos remotos ni secretos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OAuthError {
    /// Faltan datos o una URL no es válida (HTTPS, salvo loopback).
    #[error("la configuración de OAuth no es válida")]
    InvalidConfiguration,
    /// La persona canceló, se agotó el tiempo o la plataforma rechazó el acceso.
    #[error("el inicio de sesión no se completó")]
    Denied,
    /// El `state` de la vuelta no coincide: se descarta (posible redirección ajena).
    #[error("la respuesta no corresponde a este inicio de sesión")]
    StateMismatch,
    /// No se pudo hablar con la plataforma o su respuesta no se entendió.
    #[error("no se pudo canjear el código con la plataforma")]
    Exchange,
    /// Se canceló desde la app.
    #[error("cancelado")]
    Cancelled,
}

/// Datos de la plataforma y de la app registrada en ella.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct OAuthConfig {
    /// Identificador de la app registrada en la plataforma.
    pub client_id: String,
    /// Algunas plataformas (por ejemplo Google para apps de escritorio) lo exigen aunque no
    /// sea realmente secreto.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// Página de inicio de sesión de la plataforma (HTTPS).
    pub auth_url: String,
    /// Dirección donde se canjea el código y se renueva el token (HTTPS).
    pub token_url: String,
    /// Permisos pedidos (sin espacios).
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl OAuthConfig {
    /// `true` si hay cliente, ambas URLs son HTTPS (o loopback) y los alcances no tienen
    /// espacios ni controles.
    pub fn is_valid(&self) -> bool {
        let https_or_loopback = |text: &str| {
            Url::parse(text).is_ok_and(|url| {
                url.scheme() == "https"
                    || (url.scheme() == "http"
                        && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")))
            })
        };
        !self.client_id.trim().is_empty()
            && self.client_id.len() <= 256
            && https_or_loopback(&self.auth_url)
            && https_or_loopback(&self.token_url)
            && self
                .scopes
                .iter()
                .all(|s| !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control()))
    }
}

/// Tokens obtenidos de la plataforma.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Tokens {
    /// Token que se envía como `Authorization: Bearer`.
    pub access_token: String,
    /// Token para pedir otro de acceso sin volver a iniciar sesión, si la plataforma lo da.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Segundos Unix en que vence el token de acceso.
    pub expires_at: u64,
}

impl Tokens {
    /// `true` si vence dentro del margen de renovación.
    pub fn is_stale(&self, now: u64) -> bool {
        self.expires_at <= now + REFRESH_MARGIN_SECS
    }
}

/// Segundos Unix actuales.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Par PKCE: el verificador secreto y su desafío SHA-256 (método `S256`).
pub fn pkce() -> (String, String) {
    // 64 caracteres hexadecimales de dos UUID v4: dentro de los 43–128 permitidos.
    let verifier = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// Valor aleatorio para el parámetro `state`.
pub fn new_state() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Dirección a la que la plataforma devolverá el código.
pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

/// Página de inicio de sesión de la plataforma, con PKCE y `state`.
pub fn authorize_url(
    config: &OAuthConfig,
    redirect: &str,
    challenge: &str,
    state: &str,
) -> Result<Url, OAuthError> {
    if !config.is_valid() {
        return Err(OAuthError::InvalidConfiguration);
    }
    let mut url = Url::parse(&config.auth_url).map_err(|_| OAuthError::InvalidConfiguration)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &config.client_id)
            .append_pair("redirect_uri", redirect)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", state)
            // Pide también el token de renovación en plataformas que lo condicionan a esto.
            .append_pair("access_type", "offline");
        if !config.scopes.is_empty() {
            query.append_pair("scope", &config.scopes.join(" "));
        }
    }
    Ok(url)
}

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Boetos</title>\
<body style=\"font:16px system-ui;background:#0f2530;color:#eafffb;display:grid;place-items:center;height:100vh;margin:0\">\
<p>{}</p>";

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

/// Escucha en `listener` hasta recibir la vuelta del navegador y devuelve el código.
///
/// Atiende conexiones una a una; ignora las que no son `GET /callback` (por ejemplo el
/// favicon). Devuelve `StateMismatch` si el `state` no coincide y `Denied` si la plataforma
/// devolvió un error o se agotó `timeout`.
pub async fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<String, OAuthError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let (mut stream, _) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(OAuthError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => return Err(OAuthError::Denied),
            accepted = listener.accept() => accepted.map_err(|_| OAuthError::Denied)?,
        };
        let mut buffer = vec![0u8; 8192];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
        let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let target = request
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("GET "))
            .and_then(|rest| rest.split_whitespace().next())
            .map(str::to_owned);
        let parsed = target
            .as_deref()
            .and_then(|t| Url::parse(&format!("http://127.0.0.1{t}")).ok())
            .filter(|url| url.path() == "/callback");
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
        };
        let outcome = if query("state").as_deref() != Some(state) {
            Err(OAuthError::StateMismatch)
        } else if query("error").is_some() {
            Err(OAuthError::Denied)
        } else {
            query("code")
                .filter(|c| !c.is_empty())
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

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// Envía un pedido al `token_url` y arma los tokens. `previous_refresh` se conserva si la
/// plataforma no entrega uno nuevo al renovar.
async fn token_request(
    config: &OAuthConfig,
    mut form: Vec<(&str, String)>,
    previous_refresh: Option<String>,
) -> Result<Tokens, OAuthError> {
    form.push(("client_id", config.client_id.clone()));
    if let Some(secret) = config.client_secret.as_ref().filter(|s| !s.is_empty()) {
        form.push(("client_secret", secret.clone()));
    }
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form.iter().map(|(k, v)| (*k, v.as_str())))
        .finish();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| OAuthError::Exchange)?;
    let response = client
        .post(&config.token_url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|_| OAuthError::Exchange)?;
    if !response.status().is_success() {
        return Err(OAuthError::Exchange);
    }
    let body: TokenResponse = response.json().await.map_err(|_| OAuthError::Exchange)?;
    if body.access_token.is_empty() || body.access_token.chars().any(char::is_whitespace) {
        return Err(OAuthError::Exchange);
    }
    Ok(Tokens {
        access_token: body.access_token,
        refresh_token: body.refresh_token.or(previous_refresh),
        expires_at: now_secs() + body.expires_in.unwrap_or(3600),
    })
}

/// Canjea el código de autorización por tokens.
pub async fn exchange_code(
    config: &OAuthConfig,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<Tokens, OAuthError> {
    if !config.is_valid() {
        return Err(OAuthError::InvalidConfiguration);
    }
    token_request(
        config,
        vec![
            ("grant_type", "authorization_code".into()),
            ("code", code.into()),
            ("code_verifier", verifier.into()),
            ("redirect_uri", redirect.into()),
        ],
        None,
    )
    .await
}

/// Renueva el token de acceso con el de renovación.
pub async fn refresh(config: &OAuthConfig, tokens: &Tokens) -> Result<Tokens, OAuthError> {
    let refresh = tokens.refresh_token.clone().ok_or(OAuthError::Denied)?;
    token_request(
        config,
        vec![
            ("grant_type", "refresh_token".into()),
            ("refresh_token", refresh.clone()),
        ],
        Some(refresh),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(token_url: &str) -> OAuthConfig {
        OAuthConfig {
            client_id: "cliente".into(),
            client_secret: Some("secreto".into()),
            auth_url: "https://cuenta.example.com/auth".into(),
            token_url: token_url.into(),
            scopes: vec!["modelos".into(), "perfil".into()],
        }
    }

    #[test]
    fn pkce_challenge_is_the_sha256_of_the_verifier() {
        let (verifier, challenge) = pkce();
        assert!((43..=128).contains(&verifier.len()));
        assert_eq!(
            challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        );
        assert_ne!(
            pkce().0,
            verifier,
            "cada inicio de sesión usa un verificador nuevo"
        );
    }

    #[test]
    fn the_authorization_url_carries_pkce_state_and_scopes() {
        let url = authorize_url(
            &config("https://cuenta.example.com/token"),
            "http://127.0.0.1:9/callback",
            "desafio",
            "est",
        )
        .unwrap();
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "cliente");
        assert_eq!(q["code_challenge"], "desafio");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "est");
        assert_eq!(q["scope"], "modelos perfil");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:9/callback");
    }

    #[test]
    fn configuration_requires_https_except_loopback() {
        assert!(config("https://cuenta.example.com/token").is_valid());
        assert!(config("http://127.0.0.1:1/token").is_valid());
        assert!(!config("http://cuenta.example.com/token").is_valid());
        assert!(
            !OAuthConfig {
                client_id: " ".into(),
                ..config("https://a.example/t")
            }
            .is_valid()
        );
        assert!(
            !OAuthConfig {
                scopes: vec!["con espacio".into()],
                ..config("https://a.example/t")
            }
            .is_valid()
        );
    }

    async fn callback(port: u16, query: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        stream
            .write_all(format!("GET /callback?{query} HTTP/1.1\r\nhost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn the_loopback_listener_returns_the_code_and_rejects_a_wrong_state() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = CancellationToken::new();
        let wait = wait_for_code(&listener, "bueno", Duration::from_secs(5), &cancel);
        let client = async {
            // Una vuelta ajena (otro `state`) termina el intento con error.
            let page = callback(port, "code=abc&state=malo").await;
            assert!(page.contains("No se pudo completar"));
        };
        let (result, ()) = tokio::join!(wait, client);
        assert_eq!(result, Err(OAuthError::StateMismatch));

        let wait = wait_for_code(&listener, "bueno", Duration::from_secs(5), &cancel);
        let client = async {
            let page = callback(port, "code=el-codigo&state=bueno").await;
            assert!(page.contains("ya podés volver"));
        };
        let (result, ()) = tokio::join!(wait, client);
        assert_eq!(result.as_deref(), Ok("el-codigo"));
    }

    #[tokio::test]
    async fn a_platform_error_or_a_timeout_is_denied() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = CancellationToken::new();
        let wait = wait_for_code(&listener, "s", Duration::from_secs(5), &cancel);
        let client = callback(port, "error=access_denied&state=s");
        let (result, _) = tokio::join!(wait, client);
        assert_eq!(result, Err(OAuthError::Denied));
        let late = wait_for_code(&listener, "s", Duration::from_millis(50), &cancel).await;
        assert_eq!(late, Err(OAuthError::Denied));
    }

    /// Servidor de token de prueba: responde lo que se le indica y devuelve el cuerpo recibido.
    async fn token_server(reply: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://127.0.0.1:{}/token",
            listener.local_addr().unwrap().port()
        );
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0u8; 8192];
            let mut total = 0;
            loop {
                let n = stream.read(&mut buffer[total..]).await.unwrap();
                total += n;
                let text = String::from_utf8_lossy(&buffer[..total]).into_owned();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if total >= split + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buffer[..total]).into_owned()
        });
        (url, handle)
    }

    #[tokio::test]
    async fn the_code_is_exchanged_for_tokens_with_the_verifier() {
        let (url, server) =
            token_server(r#"{"access_token":"acc","refresh_token":"ref","expires_in":100}"#).await;
        let tokens = exchange_code(
            &config(&url),
            "el-codigo",
            "verif",
            "http://127.0.0.1:1/callback",
        )
        .await
        .unwrap();
        assert_eq!(tokens.access_token, "acc");
        assert_eq!(tokens.refresh_token.as_deref(), Some("ref"));
        assert!(tokens.expires_at >= now_secs() + 90);
        let received = server.await.unwrap();
        for part in [
            "grant_type=authorization_code",
            "code=el-codigo",
            "code_verifier=verif",
            "client_id=cliente",
            "client_secret=secreto",
        ] {
            assert!(received.contains(part), "{part} en {received}");
        }
    }

    #[tokio::test]
    async fn refreshing_keeps_the_old_refresh_token_when_none_comes_back() {
        let (url, server) = token_server(r#"{"access_token":"nuevo","expires_in":3600}"#).await;
        let old = Tokens {
            access_token: "viejo".into(),
            refresh_token: Some("ref".into()),
            expires_at: 0,
        };
        assert!(old.is_stale(now_secs()));
        let fresh = refresh(&config(&url), &old).await.unwrap();
        assert_eq!(fresh.access_token, "nuevo");
        assert_eq!(fresh.refresh_token.as_deref(), Some("ref"));
        assert!(!fresh.is_stale(now_secs()));
        assert!(server.await.unwrap().contains("grant_type=refresh_token"));
    }

    #[tokio::test]
    async fn a_failing_token_endpoint_is_a_stable_error() {
        let dead = "http://127.0.0.1:1/token";
        assert_eq!(
            exchange_code(&config(dead), "c", "v", "http://127.0.0.1:1/callback").await,
            Err(OAuthError::Exchange)
        );
        let none = Tokens {
            access_token: "a".into(),
            refresh_token: None,
            expires_at: 0,
        };
        assert_eq!(refresh(&config(dead), &none).await, Err(OAuthError::Denied));
    }
}

//! Tipos de proveedor y listado de modelos obtenido de la conexión real.
//!
//! El listado nunca sale de una tabla local: se pregunta al proveedor con la
//! credencial configurada, de modo que refleja lo que esa cuenta puede usar.
//! Mismas reglas de transporte que el adaptador de chat: HTTPS (o loopback),
//! sin credenciales en la URL, sin redirecciones, sin proxy ambiente y
//! respuestas acotadas. Los errores no incluyen cuerpos remotos ni secretos.

use std::time::Duration;

use reqwest::{
    Client, StatusCode,
    header::{ACCEPT, AUTHORIZATION, HeaderValue, RETRY_AFTER},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

use crate::{CancellationToken, ProviderError};

/// Tope del cuerpo de una página de modelos.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Tope de páginas que se siguen en proveedores paginados.
const MAX_PAGES: usize = 10;
/// Tope de modelos devueltos al llamador.
const MAX_MODELS: usize = 2000;
const TIMEOUT: Duration = Duration::from_secs(15);

/// Familia de API del proveedor configurado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// API oficial de OpenAI.
    OpenAi,
    /// Google Gemini (Generative Language API).
    Gemini,
    /// Servidor Ollama, local por defecto.
    Ollama,
    /// Anthropic (API de Mensajes, modelos Claude).
    Anthropic,
    /// Cualquier servicio con la API de OpenAI (LM Studio, vLLM, OpenRouter…).
    Compatible,
}

impl ProviderKind {
    /// URL base por defecto; `Compatible` no tiene y exige una explícita.
    pub const fn default_base_url(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com/v1beta"),
            Self::Ollama => Some("http://127.0.0.1:11434"),
            Self::Anthropic => Some("https://api.anthropic.com/v1"),
            Self::Compatible => None,
        }
    }
}

/// Un modelo que el proveedor declara disponible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// Identificador que se envía al pedir una respuesta.
    pub id: String,
    /// Nombre para mostrar cuando el proveedor lo informa.
    pub display_name: Option<String>,
}

pub(crate) fn client(timeout: Duration) -> Result<Client, ProviderError> {
    Client::builder()
        .tls_backend_rustls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(timeout)
        .read_timeout(timeout)
        .build()
        .map_err(|_| ProviderError::InvalidConfiguration)
}

/// Valida la URL base y devuelve si es loopback. Rechaza credenciales, query,
/// fragmento y HTTP remoto.
pub(crate) fn validate(base: &str) -> Result<(Url, bool), ProviderError> {
    let url =
        Url::parse(base.trim_end_matches('/')).map_err(|_| ProviderError::InvalidConfiguration)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.has_host()
    {
        return Err(ProviderError::InvalidConfiguration);
    }
    let loopback = match url.host() {
        Some(Host::Ipv4(a)) => a.is_loopback(),
        Some(Host::Ipv6(a)) => a.is_loopback(),
        _ => false,
    };
    match (url.scheme(), loopback) {
        ("http" | "https", true) | ("https", false) => Ok((url, loopback)),
        _ => Err(ProviderError::InvalidConfiguration),
    }
}

/// Lee el cuerpo con tope, sin confiar en `Content-Length`.
async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, ProviderError> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ProviderError::ProviderUnavailable)?
    {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(ProviderError::InvalidOutput);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(crate) fn classify(status: StatusCode, retry: Option<&HeaderValue>) -> ProviderError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProviderError::AuthRequired,
        StatusCode::TOO_MANY_REQUESTS => ProviderError::UsageLimited {
            retry_after_secs: retry
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok()),
        },
        _ => ProviderError::ProviderUnavailable,
    }
}

/// Pide una página y devuelve su JSON.
async fn fetch(
    client: &Client,
    url: Url,
    headers: Vec<(&'static str, HeaderValue)>,
    cancel: &CancellationToken,
) -> Result<Value, ProviderError> {
    let mut request = client.get(url).header(ACCEPT, "application/json");
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
        result = request.send() => result.map_err(|e| {
            if e.is_timeout() { ProviderError::ProviderTimeout } else { ProviderError::ProviderUnavailable }
        })?,
    };
    let status = response.status();
    if !status.is_success() {
        return Err(classify(status, response.headers().get(RETRY_AFTER)));
    }
    let body = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
        body = read_body(response) => body?,
    };
    serde_json::from_slice(&body).map_err(|_| ProviderError::InvalidOutput)
}

/// Une una ruta a la base sin duplicar la barra que `Url` añade a un origen vacío.
pub(crate) fn join(base: &Url, path: &str) -> Result<Url, ProviderError> {
    Url::parse(&format!("{}{path}", base.as_str().trim_end_matches('/')))
        .map_err(|_| ProviderError::InvalidConfiguration)
}

/// Versión de la API de Anthropic que se declara en cada petición.
pub(crate) const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Prefijo de una credencial obtenida por OAuth: es un token de acceso y viaja siempre como
/// `Authorization: Bearer`, sea cual sea la familia del proveedor.
pub const OAUTH_PREFIX: &str = "oauth:";

/// Encabezado de autenticación de `secret` para `kind`: la clave propia de cada familia
/// (`x-goog-api-key`, `x-api-key` o Bearer) o, si viene de OAuth, siempre Bearer.
pub(crate) fn auth_header(
    kind: ProviderKind,
    secret: &str,
) -> Result<(&'static str, HeaderValue), ProviderError> {
    if let Some(token) = secret.strip_prefix(OAUTH_PREFIX) {
        return Ok(("authorization", sensitive(&format!("Bearer {token}"))?));
    }
    Ok(match kind {
        ProviderKind::Gemini => ("x-goog-api-key", sensitive(secret)?),
        ProviderKind::Anthropic => ("x-api-key", sensitive(secret)?),
        _ => ("authorization", sensitive(&format!("Bearer {secret}"))?),
    })
}

pub(crate) fn sensitive(value: &str) -> Result<HeaderValue, ProviderError> {
    let mut header = HeaderValue::from_str(value).map_err(|_| ProviderError::AuthRequired)?;
    header.set_sensitive(true);
    Ok(header)
}

/// Lista los modelos que el proveedor ofrece con esta conexión.
///
/// `base_url` es la raíz de la API (`None` usa la de la familia; `Compatible`
/// la exige). `credential` es la clave o el token OAuth ya resuelto por el
/// host: el proveedor remoto la exige, el local (loopback) puede prescindir
/// de ella. Devuelve los modelos ordenados por id y sin duplicados; en Gemini
/// solo los que permiten generar contenido.
///
/// # Errores
/// `InvalidConfiguration` (URL o credencial malformadas), `AuthRequired`
/// (401/403 o falta de credencial remota), `UsageLimited`, `ProviderTimeout`,
/// `ProviderUnavailable`, `InvalidOutput` (cuerpo excesivo o no reconocible) y
/// `Cancelled`.
pub async fn list_models(
    kind: ProviderKind,
    base_url: Option<&str>,
    credential: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Vec<ModelEntry>, ProviderError> {
    let base = base_url
        .or(kind.default_base_url())
        .ok_or(ProviderError::InvalidConfiguration)?;
    let (base, loopback) = validate(base)?;
    let credential = match credential {
        Some(c) if !c.is_empty() && !c.chars().any(char::is_whitespace) => Some(c),
        None if loopback => None,
        _ => return Err(ProviderError::AuthRequired),
    };
    let client = client(TIMEOUT)?;
    let mut entries: Vec<ModelEntry> = Vec::new();
    match kind {
        ProviderKind::OpenAi | ProviderKind::Compatible => {
            let header = credential
                .map(|c| sensitive(&format!("Bearer {c}")).map(|v| (AUTHORIZATION.as_str(), v)))
                .transpose()?;
            let header = header.map(|(_, v)| ("authorization", v));
            let url = join(&base, "/models")?;
            let json = fetch(&client, url, header.into_iter().collect(), cancel).await?;
            for item in json["data"]
                .as_array()
                .ok_or(ProviderError::InvalidOutput)?
            {
                if let Some(id) = item["id"].as_str() {
                    entries.push(ModelEntry {
                        id: id.into(),
                        display_name: None,
                    });
                }
            }
        }
        ProviderKind::Ollama => {
            let header = credential
                .map(|c| sensitive(&format!("Bearer {c}")).map(|v| ("authorization", v)))
                .transpose()?;
            let url = join(&base, "/api/tags")?;
            let json = fetch(&client, url, header.into_iter().collect(), cancel).await?;
            for item in json["models"]
                .as_array()
                .ok_or(ProviderError::InvalidOutput)?
            {
                if let Some(id) = item["name"].as_str() {
                    entries.push(ModelEntry {
                        id: id.into(),
                        display_name: None,
                    });
                }
            }
        }
        ProviderKind::Anthropic => {
            let key = credential.ok_or(ProviderError::AuthRequired)?;
            let mut after: Option<String> = None;
            for _ in 0..MAX_PAGES {
                let mut url = join(&base, "/models")?;
                url.query_pairs_mut().append_pair("limit", "1000");
                if let Some(id) = &after {
                    url.query_pairs_mut().append_pair("after_id", id);
                }
                let headers = vec![
                    auth_header(ProviderKind::Anthropic, key)?,
                    (
                        "anthropic-version",
                        HeaderValue::from_static(ANTHROPIC_VERSION),
                    ),
                ];
                let json = fetch(&client, url, headers, cancel).await?;
                for item in json["data"]
                    .as_array()
                    .ok_or(ProviderError::InvalidOutput)?
                {
                    if let Some(id) = item["id"].as_str() {
                        entries.push(ModelEntry {
                            id: id.into(),
                            display_name: item["display_name"].as_str().map(str::to_owned),
                        });
                    }
                }
                after = json["last_id"]
                    .as_str()
                    .filter(|_| json["has_more"] == true)
                    .map(str::to_owned);
                if after.is_none() {
                    break;
                }
            }
        }
        ProviderKind::Gemini => {
            let key = credential.ok_or(ProviderError::AuthRequired)?;
            let mut token: Option<String> = None;
            for _ in 0..MAX_PAGES {
                let mut url = join(&base, "/models")?;
                url.query_pairs_mut().append_pair("pageSize", "1000");
                if let Some(t) = &token {
                    url.query_pairs_mut().append_pair("pageToken", t);
                }
                let json = fetch(
                    &client,
                    url,
                    vec![auth_header(ProviderKind::Gemini, key)?],
                    cancel,
                )
                .await?;
                for item in json["models"]
                    .as_array()
                    .ok_or(ProviderError::InvalidOutput)?
                {
                    let generates = item["supportedGenerationMethods"]
                        .as_array()
                        .is_some_and(|m| m.iter().any(|v| v == "generateContent"));
                    if let (true, Some(name)) = (generates, item["name"].as_str()) {
                        entries.push(ModelEntry {
                            id: name.strip_prefix("models/").unwrap_or(name).into(),
                            display_name: item["displayName"].as_str().map(str::to_owned),
                        });
                    }
                }
                token = json["nextPageToken"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned);
                if token.is_none() {
                    break;
                }
            }
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries.dedup_by(|a, b| a.id == b.id);
    entries.truncate(MAX_MODELS);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    /// Servidor HTTP mínimo en loopback: responde en orden y registra las peticiones.
    async fn serve(responses: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            for (status, body) in responses {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 8192];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (base, seen)
    }

    fn token() -> CancellationToken {
        CancellationToken::new()
    }

    #[tokio::test]
    async fn openai_compatible_lists_sorted_unique_ids_with_bearer() {
        let body = r#"{"data":[{"id":"gpt-b"},{"id":"gpt-a"},{"id":"gpt-b"}]}"#.to_string();
        let (base, seen) = serve(vec![(200, body)]).await;
        let models = list_models(
            ProviderKind::Compatible,
            Some(&base),
            Some("sk-secret"),
            &token(),
        )
        .await
        .unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-a", "gpt-b"]
        );
        let request = seen.lock().unwrap()[0].to_lowercase();
        assert!(request.starts_with("get /models "), "{request:?}");
        assert!(request.contains("authorization: bearer sk-secret"));
    }

    #[tokio::test]
    async fn ollama_lists_local_tags_without_credential() {
        let (base, seen) = serve(vec![(
            200,
            r#"{"models":[{"name":"llama3:8b"},{"name":"qwen3"}]}"#.into(),
        )])
        .await;
        let models = list_models(ProviderKind::Ollama, Some(&base), None, &token())
            .await
            .unwrap();
        assert_eq!(models.len(), 2);
        let request = seen.lock().unwrap()[0].to_lowercase();
        assert!(request.starts_with("get /api/tags "));
        assert!(!request.contains("authorization"));
    }

    #[tokio::test]
    async fn gemini_follows_pages_and_keeps_only_generating_models() {
        let p1 = r#"{"models":[{"name":"models/gemini-pro","displayName":"Gemini Pro","supportedGenerationMethods":["generateContent"]},{"name":"models/embed","supportedGenerationMethods":["embedContent"]}],"nextPageToken":"p2"}"#;
        let p2 = r#"{"models":[{"name":"models/gemini-flash","supportedGenerationMethods":["generateContent","countTokens"]}]}"#;
        let (base, seen) = serve(vec![(200, p1.into()), (200, p2.into())]).await;
        let models = list_models(
            ProviderKind::Gemini,
            Some(&format!("{base}/v1beta")),
            Some("g-key"),
            &token(),
        )
        .await
        .unwrap();
        assert_eq!(
            models,
            [
                ModelEntry {
                    id: "gemini-flash".into(),
                    display_name: None
                },
                ModelEntry {
                    id: "gemini-pro".into(),
                    display_name: Some("Gemini Pro".into())
                },
            ]
        );
        let requests = seen.lock().unwrap().clone();
        assert!(requests[1].contains("pageToken=p2"));
        // La clave viaja en cabecera, nunca en la URL.
        assert!(
            requests
                .iter()
                .all(|r| !r.lines().next().unwrap().contains("g-key"))
        );
        assert!(requests[0].to_lowercase().contains("x-goog-api-key: g-key"));
    }

    #[tokio::test]
    async fn failures_are_classified_without_leaking_bodies() {
        for (status, expected) in [
            (401, ProviderError::AuthRequired),
            (
                429,
                ProviderError::UsageLimited {
                    retry_after_secs: None,
                },
            ),
            (500, ProviderError::ProviderUnavailable),
        ] {
            let (base, _) = serve(vec![(status, "secret-body".into())]).await;
            let error = list_models(ProviderKind::Compatible, Some(&base), None, &token())
                .await
                .unwrap_err();
            assert_eq!(error, expected);
        }
        let (base, _) = serve(vec![(200, "no es json".into())]).await;
        assert_eq!(
            list_models(ProviderKind::Compatible, Some(&base), None, &token())
                .await
                .unwrap_err(),
            ProviderError::InvalidOutput
        );
    }

    #[tokio::test]
    async fn unsafe_or_incomplete_configuration_is_rejected_before_any_request() {
        let t = token();
        let cases: [(ProviderKind, Option<&str>, Option<&str>, ProviderError); 6] = [
            (
                ProviderKind::Compatible,
                None,
                None,
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Compatible,
                Some("http://example.com/v1"),
                Some("k"),
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Compatible,
                Some("https://u:p@example.com/v1"),
                Some("k"),
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Compatible,
                Some("https://example.com/v1?x=1"),
                Some("k"),
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::OpenAi,
                None,
                None,
                ProviderError::AuthRequired,
            ),
            (
                ProviderKind::Gemini,
                Some("http://127.0.0.1:1/v1beta"),
                None,
                ProviderError::AuthRequired,
            ),
        ];
        for (kind, base, credential, expected) in cases {
            assert_eq!(
                list_models(kind, base, credential, &t).await.unwrap_err(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn cancellation_stops_the_listing() {
        let (base, _) = serve(vec![]).await;
        let t = token();
        t.cancel();
        assert_eq!(
            list_models(ProviderKind::Ollama, Some(&base), None, &t)
                .await
                .unwrap_err(),
            ProviderError::Cancelled
        );
    }

    #[tokio::test]
    async fn anthropic_follows_pages_with_key_and_version_headers() {
        let p1 = r#"{"data":[{"id":"claude-b","display_name":"Claude B"}],"has_more":true,"last_id":"claude-b"}"#;
        let p2 = r#"{"data":[{"id":"claude-a","display_name":"Claude A"}],"has_more":false,"last_id":"claude-a"}"#;
        let (base, seen) = serve(vec![(200, p1.into()), (200, p2.into())]).await;
        let models = list_models(
            ProviderKind::Anthropic,
            Some(&format!("{base}/v1")),
            Some("sk-ant"),
            &token(),
        )
        .await
        .unwrap();
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["claude-a", "claude-b"]
        );
        let requests = seen.lock().unwrap().clone();
        assert!(requests[1].contains("after_id=claude-b"));
        let first = requests[0].to_lowercase();
        assert!(
            first.contains("x-api-key: sk-ant") && first.contains("anthropic-version: 2023-06-01")
        );
        assert!(!first.contains("authorization"));
        assert_eq!(
            list_models(
                ProviderKind::Anthropic,
                Some("http://127.0.0.1:1/v1"),
                None,
                &token()
            )
            .await
            .unwrap_err(),
            ProviderError::AuthRequired
        );
    }

    #[test]
    fn oauth_credentials_always_travel_as_bearer() {
        let (name, value) = auth_header(ProviderKind::Gemini, "oauth:tok").unwrap();
        assert_eq!(
            (name, value.to_str().unwrap()),
            ("authorization", "Bearer tok")
        );
        assert_eq!(
            auth_header(ProviderKind::Gemini, "clave").unwrap().0,
            "x-goog-api-key"
        );
        assert_eq!(
            auth_header(ProviderKind::Anthropic, "clave").unwrap().0,
            "x-api-key"
        );
        assert_eq!(
            auth_header(ProviderKind::OpenAi, "clave").unwrap().0,
            "authorization"
        );
    }
}

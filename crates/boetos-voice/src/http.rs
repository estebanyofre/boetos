//! Utilidades HTTP compartidas por los motores de nube.

use std::time::Duration;

use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::VoiceError;

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_BODY_BYTES: usize = 40 * 1024 * 1024;

/// Cliente sin proxy ni redirecciones, con tiempos acotados.
pub(crate) fn client() -> Result<Client, VoiceError> {
    Client::builder()
        .tls_backend_rustls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(TIMEOUT)
        .read_timeout(TIMEOUT)
        .build()
        .map_err(|_| VoiceError::InvalidConfiguration)
}

/// Valida la URL base: HTTPS, o HTTP solo hacia loopback; sin credenciales,
/// query ni fragmento. Devuelve la URL sin barra final.
pub(crate) fn base_url(custom: Option<&str>, official: &str) -> Result<String, VoiceError> {
    let raw = custom.unwrap_or(official).trim_end_matches('/');
    let url = Url::parse(raw).map_err(|_| VoiceError::InvalidConfiguration)?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let allowed = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !allowed
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(VoiceError::InvalidConfiguration);
    }
    Ok(raw.to_owned())
}

/// Traduce un estado HTTP de error al código de voz correspondiente.
pub(crate) fn classify(status: StatusCode) -> VoiceError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => VoiceError::AuthRequired,
        StatusCode::TOO_MANY_REQUESTS => VoiceError::UsageLimited,
        StatusCode::BAD_REQUEST
        | StatusCode::UNPROCESSABLE_ENTITY
        | StatusCode::PAYLOAD_TOO_LARGE => VoiceError::InvalidInput,
        _ => VoiceError::Unavailable,
    }
}

/// Envía el pedido y lee el cuerpo con tope, cortando si `cancel` se dispara.
pub(crate) async fn send(
    request: reqwest::RequestBuilder,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, VoiceError> {
    let work = async {
        let mut response = request.send().await.map_err(|e| {
            if e.is_timeout() {
                VoiceError::Timeout
            } else {
                VoiceError::Unavailable
            }
        })?;
        if !response.status().is_success() {
            return Err(classify(response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| VoiceError::Unavailable)?
        {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(VoiceError::Unavailable);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    };
    tokio::select! {
        () = cancel.cancelled() => Err(VoiceError::Cancelled),
        result = work => result,
    }
}

/// Igual que [`send`] pero interpreta el cuerpo como JSON.
pub(crate) async fn send_json(
    request: reqwest::RequestBuilder,
    cancel: &CancellationToken,
) -> Result<Value, VoiceError> {
    let body = send(request, cancel).await?;
    serde_json::from_slice(&body).map_err(|_| VoiceError::Unavailable)
}

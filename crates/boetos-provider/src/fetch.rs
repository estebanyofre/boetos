//! Pedidos HTTP acotados para los nodos de workflows (`http.request`, `rss.read`).
//!
//! Sin proxy del sistema, con TLS de `rustls`, plazo y tamaño máximo, y las
//! redirecciones se siguen a mano: cada destino pasa por la lista de dominios
//! permitidos antes de pedirse, así que nunca se sale de ella.

use std::time::Duration;

use reqwest::{
    Method,
    header::{HeaderName, HeaderValue},
};
use url::Url;

/// Redirecciones que se siguen como máximo.
const MAX_REDIRECTS: u8 = 5;

/// Lo que devolvió el servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// Código de estado HTTP de la respuesta final.
    pub status: u16,
    /// Cuerpo como texto (UTF-8 con reemplazo), recortado a `max_bytes`.
    pub body: String,
    /// El cuerpo era más grande que `max_bytes`.
    pub truncated: bool,
}

/// Pedido a seguir con redirecciones vigiladas.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Método HTTP (`GET`, `POST`…).
    pub method: String,
    /// URL `http` o `https` completa.
    pub url: String,
    /// Cabeceras extra; `Host` y `Content-Length` no se aceptan. Solo viajan al
    /// origen (esquema, host y puerto) de `url`: tras salir de él no se envían.
    pub headers: Vec<(String, String)>,
    /// Cuerpo opcional.
    pub body: Option<String>,
    /// Plazo total del pedido, en milisegundos.
    pub timeout_ms: u64,
    /// Tope de bytes del cuerpo de la respuesta.
    pub max_bytes: usize,
}

/// Hace el pedido. `allow` recibe cada URL (la inicial y cada redirección) y
/// devuelve el motivo si no se debe pedir.
///
/// # Errores
/// Texto para la persona: URL o cabecera inválida, destino no permitido,
/// redirección de `https` a `http`,
/// demasiadas redirecciones, plazo vencido o falla de red. No incluye el
/// cuerpo ni las cabeceras del pedido.
pub async fn fetch(
    request: &FetchRequest,
    allow: impl Fn(&str) -> Result<(), String>,
) -> Result<Fetched, String> {
    let client = reqwest::Client::builder()
        .tls_backend_rustls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_millis(request.timeout_ms.max(1)))
        .build()
        .map_err(|_| "no se pudo preparar el cliente HTTP".to_owned())?;
    let mut method = Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| format!("el método «{}» no es válido", request.method))?;
    let mut url = Url::parse(&request.url).map_err(|_| "la URL no es válida".to_owned())?;
    let mut body = request.body.clone();
    let origin = url.origin();
    for hop in 0..=MAX_REDIRECTS {
        allow(url.as_str())?;
        let mut builder = client.request(method.clone(), url.clone());
        for (name, value) in &request.headers {
            let lower = name.to_ascii_lowercase();
            if lower == "host" || lower == "content-length" {
                return Err(format!("la cabecera «{name}» no se puede fijar"));
            }
            // Cualquier cabecera propia puede llevar una credencial: ninguna va a
            // otro origen, aunque la lista de dominios lo permita.
            if url.origin() != origin {
                continue;
            }
            builder = builder.header(
                HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| format!("la cabecera «{name}» no es válida"))?,
                HeaderValue::from_str(value)
                    .map_err(|_| format!("el valor de la cabecera «{name}» no es válido"))?,
            );
        }
        if let Some(text) = &body {
            builder = builder.body(text.clone());
        }
        let mut response = builder.send().await.map_err(|error| {
            if error.is_timeout() {
                "el sitio no respondió a tiempo".to_owned()
            } else {
                "no se pudo conectar con el sitio".to_owned()
            }
        })?;
        let status = response.status();
        if status.is_redirection()
            && let Some(location) = response.headers().get(reqwest::header::LOCATION)
        {
            if hop == MAX_REDIRECTS {
                return Err("demasiadas redirecciones".into());
            }
            let location = location
                .to_str()
                .map_err(|_| "la redirección no es válida".to_owned())?;
            let next = url
                .join(location)
                .map_err(|_| "la redirección no es válida".to_owned())?;
            check_redirect(&url, &next)?;
            url = next;
            if matches!(status.as_u16(), 301..=303) {
                method = Method::GET;
                body = None;
            }
            continue;
        }
        let mut data = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "se cortó la respuesta del sitio".to_owned())?
        {
            let room = request.max_bytes.saturating_sub(data.len());
            if chunk.len() > room {
                data.extend_from_slice(&chunk[..room]);
                truncated = true;
                break;
            }
            data.extend_from_slice(&chunk);
        }
        return Ok(Fetched {
            status: status.as_u16(),
            body: String::from_utf8_lossy(&data).into_owned(),
            truncated,
        });
    }
    Err("demasiadas redirecciones".into())
}

/// Rechaza las redirecciones que quitan el cifrado.
///
/// # Errores
/// `from` es `https` y `to` es `http`.
fn check_redirect(from: &Url, to: &Url) -> Result<(), String> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return Err("el sitio redirige de https a http".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    /// Servidor que contesta cada conexión con la respuesta que da `reply`.
    async fn serve(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buffer = vec![0u8; 4096];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let _ = socket.write_all(reply(&head).as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        port
    }

    fn get(url: String) -> FetchRequest {
        FetchRequest {
            method: "GET".into(),
            url,
            headers: vec![],
            body: None,
            timeout_ms: 5000,
            max_bytes: 1024,
        }
    }

    #[tokio::test]
    async fn a_redirect_to_a_domain_outside_the_list_is_never_requested() {
        let port = serve(|_| {
            "HTTP/1.1 302 Found\r\nLocation: http://localhost.evil.test:1/x\r\nContent-Length: 0\r\n\r\n".into()
        })
        .await;
        let error = fetch(&get(format!("http://127.0.0.1:{port}/")), |url| {
            if url.contains("127.0.0.1") {
                Ok(())
            } else {
                Err(format!("destino no permitido: {url}"))
            }
        })
        .await
        .unwrap_err();
        assert!(error.contains("destino no permitido"), "{error}");
    }

    #[tokio::test]
    async fn a_same_domain_redirect_is_followed_and_the_body_is_capped() {
        let big = "x".repeat(5000);
        let port = serve(move |head| {
            if head.starts_with("GET /a ") {
                "HTTP/1.1 301 Moved\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n".into()
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{big}",
                    big.len()
                )
            }
        })
        .await;
        let fetched = fetch(&get(format!("http://127.0.0.1:{port}/a")), |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(fetched.status, 200);
        assert_eq!(fetched.body.len(), 1024);
        assert!(fetched.truncated);
    }

    /// Redirige al destino `location` y devuelve las cabeceras que llegaron a `b`.
    async fn head_after_redirect(location_host: &str) -> String {
        let seen = Arc::new(Mutex::new(String::new()));
        let record = seen.clone();
        let other = serve(move |head| {
            *record.lock().unwrap() = head.to_owned();
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".into()
        })
        .await;
        let location = format!("http://{location_host}:{other}/b");
        let port = serve(move |_| {
            format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n")
        })
        .await;
        let mut request = get(format!("http://127.0.0.1:{port}/a"));
        request.headers = vec![
            ("X-Api-Key".into(), "secreto".into()),
            ("Authorization".into(), "Bearer secreto".into()),
        ];
        fetch(&request, |_| Ok(())).await.unwrap();
        seen.lock().unwrap().to_ascii_lowercase()
    }

    #[tokio::test]
    async fn no_custom_header_reaches_another_port_or_host() {
        for host in ["127.0.0.1", "localhost"] {
            let head = head_after_redirect(host).await;
            assert!(head.starts_with("get /b "), "{head}");
            assert!(!head.contains("secreto"), "{head}");
        }
    }

    #[tokio::test]
    async fn custom_headers_follow_a_redirect_within_the_origin() {
        let port = serve(|head| {
            if head.starts_with("GET /a ") {
                "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n".into()
            } else {
                let status = if head.contains("secreto") { 200 } else { 401 };
                format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n")
            }
        })
        .await;
        let mut request = get(format!("http://127.0.0.1:{port}/a"));
        request.headers = vec![("x-api-key".into(), "secreto".into())];
        assert_eq!(fetch(&request, |_| Ok(())).await.unwrap().status, 200);
    }

    #[test]
    fn a_redirect_from_https_to_http_is_rejected() {
        let url = |text: &str| Url::parse(text).unwrap();
        let secure = url("https://example.test/a");
        assert!(check_redirect(&secure, &url("http://example.test/a")).is_err());
        assert!(check_redirect(&secure, &url("https://other.test/")).is_ok());
        assert!(check_redirect(&url("http://example.test/"), &secure).is_ok());
    }
}

//! Pedidos HTTP acotados para los nodos de workflows (`http.request`, `rss.read`).
//!
//! Sin proxy del sistema, con TLS de `rustls`, plazo y tamaño máximo, y las
//! redirecciones se siguen a mano: cada destino pasa por la lista de dominios
//! permitidos antes de pedirse, así que nunca se sale de ella.

use std::{
    future::{Future, ready},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use reqwest::{
    Method,
    header::{HeaderName, HeaderValue},
};
use url::{Host, Url};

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
    /// URL final después de las redirecciones.
    pub url: Url,
    /// Tipo declarado por el servidor, sin interpretar sus parámetros.
    pub content_type: Option<String>,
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
    let client = client_builder()
        .build()
        .map_err(|_| "no se pudo preparar el cliente HTTP".to_owned())?;
    fetch_bounded(request, allow, |_| ready(Ok(client.clone()))).await
}

/// Pide una página pública HTTP(S), verificando y fijando la IP de cada salto.
/// Devuelve la respuesta acotada por `request` o el motivo del rechazo/fallo.
pub(crate) async fn fetch_public(request: &FetchRequest) -> Result<Fetched, String> {
    fetch_bounded(
        request,
        |_| Ok(()),
        |url| async move { pinned_client(&url, resolve_host, public_ip).await },
    )
    .await
}

/// Aplica un único plazo a todo el pedido, también a DNS y a las redirecciones.
/// `client` prepara el transporte de cada salto; `allow` impone las reglas del llamador.
async fn fetch_bounded<F>(
    request: &FetchRequest,
    allow: impl Fn(&str) -> Result<(), String>,
    client: impl Fn(Url) -> F,
) -> Result<Fetched, String>
where
    F: Future<Output = Result<reqwest::Client, String>>,
{
    tokio::time::timeout(
        Duration::from_millis(request.timeout_ms.max(1)),
        fetch_hops(request, allow, client),
    )
    .await
    .map_err(|_| "el sitio no respondió a tiempo".to_owned())?
}

/// Construye el transporte sin proxy, redirecciones ni reintentos implícitos.
fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .tls_backend_rustls()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
}

/// Atiende cada salto con la política pedida y lee como máximo `request.max_bytes`.
/// Los errores de la red se describen sin copiar direcciones ni contenido a su texto.
async fn fetch_hops<F>(
    request: &FetchRequest,
    allow: impl Fn(&str) -> Result<(), String>,
    client: impl Fn(Url) -> F,
) -> Result<Fetched, String>
where
    F: Future<Output = Result<reqwest::Client, String>>,
{
    let mut method = Method::from_bytes(request.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| format!("el método «{}» no es válido", request.method))?;
    let mut url = Url::parse(&request.url).map_err(|_| "la URL no es válida".to_owned())?;
    let mut body = request.body.clone();
    let origin = url.origin();
    for hop in 0..=MAX_REDIRECTS {
        allow(url.as_str())?;
        let client = client(url.clone()).await?;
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
        url.set_fragment(None);
        return Ok(Fetched {
            status: status.as_u16(),
            body: String::from_utf8_lossy(&data).into_owned(),
            truncated,
            url,
            content_type: response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        });
    }
    Err("demasiadas redirecciones".into())
}

/// Interpreta una dirección web absoluta sin credenciales, con host y de hasta
/// 2048 bytes. Devuelve el URL sin fragmento o un error apto para mostrar.
pub(crate) fn web_url(text: &str) -> Result<Url, String> {
    let mut url = Url::parse(text).map_err(|_| "la URL no es válida".to_owned())?;
    if text.len() > 2048
        || url.as_str().len() > 2048
        || text.chars().any(char::is_control)
        || !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("se necesita una URL HTTP(S) sin credenciales".into());
    }
    url.set_fragment(None);
    Ok(url)
}

/// Resuelve `host` y `port` con el resolvedor del SO, o devuelve un error sin
/// exponer detalles del nombre al registro.
async fn resolve_host(host: String, port: u16) -> Result<Vec<SocketAddr>, String> {
    tokio::net::lookup_host((host.as_str(), port))
        .await
        .map(|addresses| addresses.collect())
        .map_err(|_| "no se pudo resolver el sitio".to_owned())
}

struct NoSecondLookup;

impl reqwest::dns::Resolve for NoSecondLookup {
    /// Bloquea cualquier intento del conector de resolver un nombre que no
    /// coincida con la entrada ya comprobada para este salto.
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(ready(
            Err("no se permite una segunda resolución DNS".into()),
        ))
    }
}

/// Resuelve una vez el host de `url` con `resolve` y entrega esas IP al conector.
/// Mantiene el nombre original para HTTP y TLS. Si `allowed` rechaza alguna IP
/// falla antes de conectar aunque la respuesta DNS incluya otras admitidas.
async fn pinned_client<F>(
    url: &Url,
    resolve: impl Fn(String, u16) -> F,
    allowed: impl Fn(IpAddr) -> bool,
) -> Result<reqwest::Client, String>
where
    F: Future<Output = Result<Vec<SocketAddr>, String>>,
{
    let url = web_url(url.as_str())?;
    let host = url.host().ok_or("la URL no tiene host")?;
    let mut builder = client_builder().dns_resolver(Arc::new(NoSecondLookup));
    let private = "la lectura web solo permite direcciones IP públicas";
    match host {
        Host::Ipv4(ip) if !allowed(ip.into()) => return Err(private.into()),
        Host::Ipv6(ip) if !allowed(ip.into()) => return Err(private.into()),
        Host::Domain(name) => {
            let port = url.port_or_known_default().ok_or("puerto inválido")?;
            let addresses = resolve(name.to_owned(), port).await?;
            if addresses.is_empty() {
                return Err("no se pudo resolver el sitio".into());
            }
            if addresses.iter().any(|addr| !allowed(addr.ip())) {
                return Err(private.into());
            }
            builder = builder.resolve_to_addrs(name, &addresses);
        }
        _ => {}
    }
    builder
        .build()
        .map_err(|_| "no se pudo preparar el cliente HTTP".into())
}

/// Distingue IP públicas de rangos locales, reservados y de transición. Trata
/// IPv4 mapeada como IPv4 para que no le saltee sus restricciones.
fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!(
                (a, b, c),
                (0 | 10 | 127 | 224..=255, _, _)
                    | (100, 64..=127, _)
                    | (169, 254, _)
                    | (172, 16..=31, _)
                    | (192, 0, 0 | 2)
                    | (192, 88, 99)
                    | (192, 168, _)
                    | (198, 18 | 19, _)
                    | (198, 51, 100)
                    | (203, 0, 113)
            )
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!((a, b), (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _))
        }
    }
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
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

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

    /// IPv4, IPv6 y IPv4 mapeada aplican el mismo límite de red pública.
    #[test]
    fn private_and_special_ip_ranges_are_denied() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.31.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::",
            "::1",
            "::127.0.0.1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.1",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "64:ff9b::a00:1",
            "2002:a00:1::",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "::ffff:1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Una respuesta DNS que mezcla una IP pública con una privada no habilita el salto.
    #[tokio::test]
    async fn dns_cannot_mix_a_public_address_with_a_private_one() {
        let url = Url::parse("http://fake.invalid/").unwrap();
        let result = pinned_client(
            &url,
            async |_, _| {
                Ok(vec![
                    "1.1.1.1:80".parse().unwrap(),
                    "[::ffff:127.0.0.1]:80".parse().unwrap(),
                ])
            },
            public_ip,
        )
        .await;
        assert!(result.unwrap_err().contains("IP públicas"));
    }

    /// El conector usa la IP comprobada una sola vez; cada redirección vuelve a
    /// comprobarse y no alcanza localhost, ni siquiera con un DNS que cambia.
    #[tokio::test]
    async fn dns_is_pinned_until_the_next_redirect_and_then_checked_again() {
        for location in ["http://localhost", "http://fake.invalid"] {
            let count = Arc::new(AtomicUsize::new(0));
            let served = count.clone();
            let port = serve(move |head| {
                if head.starts_with("GET /first ") {
                    served.fetch_add(1, Ordering::SeqCst);
                } else {
                    served.fetch_add(100, Ordering::SeqCst);
                }
                format!("HTTP/1.1 302 Found\r\nLocation: {location}:{}/next\r\nContent-Length: 0\r\n\r\n",
                    head.lines().find_map(|line| line.strip_prefix("host: "))
                        .and_then(|host| host.rsplit_once(':')).unwrap().1)
            }).await;
            let lookups = AtomicUsize::new(0);
            let result = fetch_bounded(
                &get(format!("http://fake.invalid:{port}/first")),
                |_| Ok(()),
                |url| {
                    let lookups = &lookups;
                    async move {
                        pinned_client(
                            &url,
                            async |name, port| {
                                let attempt = lookups.fetch_add(1, Ordering::SeqCst);
                                let address = if attempt == 0 && name == "fake.invalid" {
                                    "127.0.0.1"
                                } else {
                                    "127.0.0.2"
                                };
                                Ok(vec![format!("{address}:{port}").parse().unwrap()])
                            },
                            |ip| ip.to_string() == "127.0.0.1",
                        )
                        .await
                    }
                },
            )
            .await;
            // La prueba no usa IP públicas: el servidor escucha en 127.0.0.1,
            // la única excepción de la política inyectada para el primer salto.
            assert!(result.unwrap_err().contains("IP públicas"));
            assert_eq!(lookups.load(Ordering::SeqCst), 2);
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
    }

    /// El plazo no se renueva por salto: una conexión muda se corta en milisegundos.
    #[tokio::test]
    async fn a_stalled_site_is_cut_off_by_the_fetch_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut request = get(format!("http://{}/", listener.local_addr().unwrap()));
        request.timeout_ms = 30;
        let (_, result) = tokio::join!(listener.accept(), fetch(&request, |_| Ok(())));
        assert!(result.unwrap_err().contains("a tiempo"));
    }
}

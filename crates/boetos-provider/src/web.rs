//! Búsqueda intercambiable y extracción de texto sin cargar recursos de la página.

use std::collections::HashSet;

use async_trait::async_trait;
use dom_query::Document;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::fetch::{FetchRequest, Fetched, fetch, fetch_public, web_url};

const MAX_BYTES: usize = 512 * 1024;
const TEXT_CHARS: usize = 6_000;
const MAX_RESULTS: usize = 6;
/// Plazo en milisegundos por búsqueda o lectura, incluido DNS, saltos y cuerpo.
pub const REQUEST_MS: u64 = 5_000;

/// Un candidato encontrado por el buscador; todavía no es una fuente leída.
#[derive(Debug, Deserialize, Serialize)]
pub struct SearchHit {
    /// URL candidata, no comprobada con una lectura.
    pub url: String,
    /// Título informado por SearXNG, acotado antes de entregarlo al modelo.
    #[serde(default)]
    pub title: String,
}

/// Puerto de búsqueda. El modelo propone la consulta, nunca el destino.
#[async_trait]
pub trait SearchService: Send + Sync {
    /// Busca `query` y devuelve candidatos, una lista vacía, o un motivo de error
    /// apto para mostrar sin repetir la consulta ni datos del servidor.
    async fn search(&self, query: &str) -> Result<Vec<SearchHit>, String>;
}

/// Selecciona el servicio integrado a partir de la dirección elegida por la
/// persona. Devuelve el puerto de búsqueda, o un error si la dirección es inválida.
pub fn configured_search(address: &str) -> Result<impl SearchService, String> {
    Searxng::new(address)
}

/// Instancia de SearXNG que eligió la persona. Puede usar una dirección local.
struct Searxng(Url);

impl Searxng {
    /// Convierte una dirección base HTTP(S) `base` sin parámetros ni credenciales
    /// en el buscador de esa instancia. Falla si no es una dirección válida.
    fn new(base: &str) -> Result<Self, String> {
        let mut url = web_url(base)?;
        if url.query().is_some() || base.contains('#') {
            return Err("la dirección de SearXNG no lleva parámetros ni fragmento".into());
        }
        url.path_segments_mut()
            .map_err(|_| "la ruta de SearXNG no es válida".to_owned())?
            .pop_if_empty()
            .push("search");
        Ok(Self(url))
    }
}

#[async_trait]
impl SearchService for Searxng {
    async fn search(&self, query: &str) -> Result<Vec<SearchHit>, String> {
        #[derive(Deserialize)]
        struct Reply {
            results: Vec<SearchHit>,
        }

        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", query)
            .append_pair("format", "json")
            .finish();
        let response = fetch(
            &FetchRequest {
                method: "POST".into(),
                url: self.0.to_string(),
                headers: vec![(
                    "content-type".into(),
                    "application/x-www-form-urlencoded".into(),
                )],
                body: Some(body),
                timeout_ms: REQUEST_MS,
                max_bytes: MAX_BYTES,
            },
            |url| {
                if url == self.0.as_str() {
                    Ok(())
                } else {
                    Err("SearXNG intentó redirigir fuera de la dirección configurada".into())
                }
            },
        )
        .await?;
        if !(200..300).contains(&response.status) || response.truncated {
            return Err("SearXNG no devolvió una respuesta JSON utilizable; revisá la instancia y que tenga habilitado el formato JSON".into());
        }
        let reply: Reply = serde_json::from_str(&response.body)
            .map_err(|_| "SearXNG no devolvió resultados en formato JSON".to_owned())?;
        let mut seen = HashSet::new();
        Ok(reply
            .results
            .into_iter()
            .filter_map(|hit| {
                let url = web_url(&hit.url).ok()?.to_string();
                seen.insert(url.clone()).then(|| SearchHit {
                    url,
                    title: hit.title.chars().take(160).collect(),
                })
            })
            .take(MAX_RESULTS)
            .collect())
    }
}

/// Página que se pudo leer: texto plano y dirección final efectivamente pedida.
#[derive(Debug)]
pub struct Page {
    /// Dirección final de la respuesta HTTP exitosa.
    pub url: String,
    /// Texto plano de la página, acotado por caracteres.
    pub text: String,
    /// Si se alcanzó el límite de bytes descargados o caracteres entregados.
    pub truncated: bool,
}

/// Comprueba formato y tamaño de `address` sin consultar DNS. Devuelve la
/// dirección normalizada o un error de formato, antes de mostrar una tarjeta.
pub fn page_address(address: &str) -> Result<String, String> {
    web_url(address).map(|url| url.to_string())
}

/// Lee HTML o texto plano en `address`, sin descargar archivos auxiliares.
/// Devuelve texto visible acotado o el motivo por el que no hay una fuente.
pub async fn read_page(address: &str) -> Result<Page, String> {
    let url = web_url(address)?;
    let response = fetch_public(&FetchRequest {
        method: "GET".into(),
        url: url.to_string(),
        headers: vec![("accept".into(), "text/html, text/plain".into())],
        body: None,
        timeout_ms: REQUEST_MS,
        max_bytes: MAX_BYTES,
    })
    .await?;
    extract_page(response)
}

/// Convierte una respuesta HTTP acotada en página leída. Rechaza estados de
/// error, medios no textuales y páginas sin texto legible.
fn extract_page(response: Fetched) -> Result<Page, String> {
    if !(200..300).contains(&response.status) {
        return Err(format!("la página respondió con HTTP {}", response.status));
    }
    let media = response
        .content_type
        .as_deref()
        .and_then(|kind| kind.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let text = match media.as_str() {
        "text/html" | "application/xhtml+xml" => extract(&response.body),
        "text/plain" => response.body,
        _ => return Err("el sitio no devolvió HTML ni texto plano".into()),
    };
    let mut chars = text.trim().chars();
    let text: String = chars.by_ref().take(TEXT_CHARS).collect();
    if text.is_empty() {
        return Err("la página no tiene texto legible".into());
    }
    Ok(Page {
        url: response.url.to_string(),
        text,
        truncated: response.truncated || chars.next().is_some(),
    })
}

/// Prefiere el texto de `main` y `article`; si no hay, toma el texto general
/// sin navegación. El analizador HTML (ya usado por Tauri) no interpreta CSS,
/// ejecuta scripts ni descarga recursos; devuelve texto plano.
fn extract(html: &str) -> String {
    let document = Document::from(html);
    document.select("head, script, style, template, noscript, nav, aside, footer, svg, iframe, textarea, [hidden], [aria-hidden=true]").remove();
    ["main, [role=main]", "article", "body"]
        .into_iter()
        .map(|selector| document.select_single(selector).formatted_text())
        .find(|text| !text.trim().is_empty())
        .map_or_else(String::new, |text| text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    /// Responde una consulta de búsqueda local, devolviendo conexión y pedido
    /// para poder comprobar los campos exactos enviados al servidor.
    async fn searxng_reply(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/local", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            loop {
                let size = stream.read(&mut chunk).await.unwrap();
                assert!(size > 0);
                request.extend_from_slice(&chunk[..size]);
                if request.ends_with(b"q=clima+%26+mar&format=json") {
                    break;
                }
                assert!(request.len() < 4096);
            }
            stream.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ).as_bytes()).await.unwrap();
            String::from_utf8(request).unwrap()
        });
        (base, server)
    }

    /// SearXNG de loopback recibe solo la consulta codificada; no se leen sus resultados.
    #[tokio::test]
    async fn searxng_sends_only_the_query_and_reports_empty_results() {
        for body in [
            r#"{"results":[]}"#,
            r#"{"results":[{"url":"https://fake.invalid/a#fragmento","title":"A"},{"url":"https://fake.invalid/a"},{"url":"file:///local"}]}"#,
        ] {
            let (base, server) = searxng_reply(body).await;
            let hits = Searxng::new(&base)
                .unwrap()
                .search("clima & mar")
                .await
                .unwrap();
            assert!(
                server
                    .await
                    .unwrap()
                    .starts_with("POST /local/search HTTP/1.1")
            );
            if body == r#"{"results":[]}"# {
                assert!(hits.is_empty());
            } else {
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].url, "https://fake.invalid/a");
            }
            assert!(read_page(&base).await.unwrap_err().contains("IP públicas"));
        }
    }

    /// Sin un servicio escuchando se devuelve error en lugar de resultados.
    #[tokio::test]
    async fn a_server_that_disconnects_without_reply_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let close = tokio::spawn(async move {
            drop(listener.accept().await.unwrap());
        });
        assert!(
            Searxng::new(&base)
                .unwrap()
                .search("consulta")
                .await
                .is_err()
        );
        close.await.unwrap();
    }

    /// El texto principal conserva entidades y separaciones; ignora código, navegación y ocultos.
    #[test]
    fn extracts_the_main_text_from_saved_html() {
        let html = include_str!("../tests/fixtures/web_page.html");
        let text = extract(html);
        assert_eq!(
            text.split_whitespace().collect::<Vec<_>>().join(" "),
            "Viento & mar El oleaje sube mañana."
        );
        assert_eq!(
            extract("<div>Primero <b>segundo</b>.</div>"),
            "Primero segundo."
        );
    }

    /// El resultado conserva como fuente la URL final y señala que se recortó el texto.
    #[test]
    fn caps_the_size_of_extracted_text_before_reporting_a_source() {
        let page = extract_page(Fetched {
            status: 200,
            body: format!("<main>{}</main>", "á".repeat(TEXT_CHARS + 20)),
            truncated: false,
            url: Url::parse("https://fake.invalid/final").unwrap(),
            content_type: Some("text/html; charset=utf-8".into()),
        })
        .unwrap();
        assert_eq!(page.url, "https://fake.invalid/final");
        assert_eq!(page.text.chars().count(), TEXT_CHARS);
        assert!(page.truncated);
    }
}

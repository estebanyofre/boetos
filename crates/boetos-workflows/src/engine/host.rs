//! Lo que el motor le pide al resto de la app. El motor no sabe cómo se
//! muestra un aviso ni a qué proveedor se le habla: `src-tauri` implementa
//! este puerto sobre lo que ya existe.
//!
//! Cada método recibe una **clave de idempotencia** (`run:camino:intento`): si
//! un efecto ya ocurrió con esa clave, el host puede reconocerlo y no repetirlo.

use async_trait::async_trait;
use serde_json::Value;

/// Pedido al modelo de lenguaje.
#[derive(Clone, Debug, PartialEq)]
pub struct LlmRequest {
    pub prompt: String,
    pub system: Option<String>,
    /// Vacío = el modelo configurado.
    pub model: Option<String>,
    /// Provider output cap in tokens; the engine sets it after reserving the input.
    pub max_tokens: Option<u32>,
    /// JSON Schema de la respuesta. El motor valida lo que vuelve.
    pub output_schema: Option<Value>,
}

/// Respuesta del modelo.
#[derive(Clone, Debug, PartialEq)]
pub struct LlmReply {
    pub text: String,
    /// Confirmed input and output counts; if missing, the engine estimates them by bytes.
    pub usage: Option<(u64, u64)>,
}

/// Whether a failed host call may have reached a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmFailure {
    /// Validation or configuration rejected the call before sending it.
    NotSent(String),
    /// The request may have been processed; the full reservation still counts.
    UnknownUsage(String),
}

/// Resultado de una herramienta MCP o de la lectura de un recurso.
#[derive(Clone, Debug, PartialEq)]
pub struct McpReply {
    /// Texto del resultado. Es dato no confiable.
    pub text: String,
    /// La herramienta informó un error propio.
    pub is_error: bool,
}

/// Pedido HTTP ya validado por el motor contra `permissions.net`.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout_ms: u64,
    /// Tope de bytes de la respuesta; el resto se descarta.
    pub max_bytes: usize,
    /// Dominios permitidos: el host los vuelve a exigir en cada redirección.
    pub allowed_domains: Vec<String>,
}

/// Respuesta HTTP con el cuerpo como texto.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpReply {
    pub status: u16,
    pub body: String,
    /// El cuerpo se recortó al tope pedido.
    pub truncated: bool,
}

/// Dominio de una URL `http(s)`, en minúsculas y sin puerto ni credenciales.
///
/// # Errores
/// La URL no es `http`/`https`, trae usuario o contraseña, o no tiene dominio.
pub fn url_host(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("la URL debe empezar con http:// o https://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err("la URL no puede llevar usuario ni contraseña".into());
    }
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return Err("la URL no tiene dominio".into());
    }
    Ok(host.to_ascii_lowercase())
}

/// Si el dominio de `url` está en la lista. Cada entrada es un dominio exacto
/// (`api.ejemplo.com`) o un comodín de subdominios (`*.ejemplo.com`).
///
/// # Errores
/// La URL no es válida o su dominio no está permitido.
pub fn check_domain(url: &str, allowed: &[String]) -> Result<(), String> {
    let host = url_host(url)?;
    let ok = allowed.iter().any(|entry| {
        let entry = entry.to_ascii_lowercase();
        match entry.strip_prefix("*.") {
            Some(suffix) => host.len() > suffix.len() && host.ends_with(&format!(".{suffix}")),
            None => host == entry,
        }
    });
    if ok {
        Ok(())
    } else {
        Err(format!(
            "«{host}» no está en los dominios permitidos del workflow (`permissions.net`)"
        ))
    }
}

/// Compara el token esperado con el recibido sin salir antes de tiempo: el
/// corte temprano filtraría cuánto del prefijo coincide. Sin token esperado
/// (vacío) nada pasa.
pub fn webhook_token_matches(expected: &str, provided: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let (expected, provided) = (expected.as_bytes(), provided.as_bytes());
    let mut diff = (expected.len() ^ provided.len()) as u32;
    for index in 0..expected.len().max(provided.len()) {
        let left = expected.get(index).copied().unwrap_or(0);
        let right = provided.get(index).copied().unwrap_or(0);
        diff |= u32::from(left ^ right);
    }
    diff == 0
}

const UNAVAILABLE: &str = "esta capacidad no está disponible en este equipo";

/// Capacidades de la app que usan los nodos con efectos.
///
/// Los errores son texto para la persona: llegan tal cual al historial del run.
#[async_trait]
pub trait NodeHost: Send + Sync {
    /// Notificación del sistema operativo.
    async fn notify(&self, key: &str, title: &str, body: &str) -> Result<(), String>;
    /// Lee un texto con la voz configurada.
    async fn speak(&self, key: &str, text: &str) -> Result<(), String>;
    /// Deja un chat nuevo en el panel con un aviso.
    async fn show_in_panel(&self, key: &str, title: &str, body: &str) -> Result<(), String>;
    /// Bounds input tokens for `request` before sending it. The default covers
    /// byte-based tokenization and allows for the chat template and schema prompt.
    fn llm_input_bound(&self, request: &LlmRequest) -> u64 {
        let system_bytes = request.system.as_ref().map_or(0, String::len);
        let schema_bytes = request
            .output_schema
            .as_ref()
            .map_or(0, |schema| schema.to_string().len());
        (request.prompt.len() as u64)
            .saturating_add(system_bytes as u64)
            .saturating_add(schema_bytes as u64)
            .saturating_add(128)
    }
    /// `false` si la vía configurada no admite tope de salida: esa llamada aparta todo el saldo,
    /// corre sola dentro de su presupuesto y puede pasarse en lo que dure su respuesta.
    async fn llm_caps_output(&self) -> bool {
        true
    }
    /// Consulta al modelo. El contenido sale hacia el proveedor configurado.
    /// The host must respect the input bound and, if it can, set the provider output cap.
    async fn llm(&self, key: &str, request: LlmRequest) -> Result<LlmReply, LlmFailure>;

    /// Llama a la herramienta `tool` del servidor MCP `server` (ambos fijos en
    /// la definición). El host exige el permiso «siempre» de esa herramienta.
    /// Con `read_only` rechaza las que el servidor no declara de solo lectura.
    async fn mcp_call(
        &self,
        _key: &str,
        _server: &str,
        _tool: &str,
        _arguments: Value,
        _read_only: bool,
    ) -> Result<McpReply, String> {
        Err(UNAVAILABLE.into())
    }

    /// Texto del portapapeles; vacío si no tiene texto.
    async fn clipboard_read(&self, _key: &str) -> Result<String, String> {
        Err(UNAVAILABLE.into())
    }

    /// Reemplaza el contenido del portapapeles.
    async fn clipboard_write(&self, _key: &str, _text: &str) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    /// Abre en el navegador una URL `http(s)` que el motor ya validó.
    async fn open_url(&self, _key: &str, _url: &str) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    /// Abre el programa `path` (declarado en `permissions.apps`) sin argumentos.
    async fn open_app(&self, _key: &str, _path: &str) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    /// Lee el recurso `uri` del servidor MCP `server` (ambos fijos en la definición).
    async fn mcp_read_resource(
        &self,
        _key: &str,
        _server: &str,
        _uri: &str,
    ) -> Result<McpReply, String> {
        Err(UNAVAILABLE.into())
    }

    /// Pedido HTTP. Nunca sigue una redirección a un dominio fuera de la lista.
    async fn http(&self, _key: &str, _request: HttpRequest) -> Result<HttpReply, String> {
        Err(UNAVAILABLE.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_host_of_a_url_ignores_port_case_and_rejects_credentials() {
        assert_eq!(
            url_host("https://API.Ejemplo.com:8443/x?y=1").unwrap(),
            "api.ejemplo.com"
        );
        assert!(url_host("https://user:pass@a.com/").is_err());
        assert!(url_host("ftp://a.com").is_err());
        assert!(url_host("https:///x").is_err());
    }

    #[test]
    fn webhook_tokens_match_only_when_equal_and_expected_is_not_empty() {
        assert!(webhook_token_matches("secreto-123", "secreto-123"));
        assert!(!webhook_token_matches("secreto-123", "secreto-124"));
        assert!(!webhook_token_matches("secreto-123", "secreto"));
        assert!(!webhook_token_matches("secreto-123", ""));
        assert!(!webhook_token_matches("", ""));
        assert!(!webhook_token_matches("", "x"));
    }

    #[test]
    fn domains_match_exactly_or_by_explicit_wildcard() {
        let allowed = list(&["api.ejemplo.com", "*.cdn.com"]);
        assert!(check_domain("https://api.ejemplo.com/a", &allowed).is_ok());
        assert!(check_domain("https://x.cdn.com/a", &allowed).is_ok());
        assert!(
            check_domain("https://cdn.com/a", &allowed).is_err(),
            "el comodín no incluye la raíz"
        );
        assert!(check_domain("https://ejemplo.com/a", &allowed).is_err());
        assert!(check_domain("https://api.ejemplo.com.evil.com/a", &allowed).is_err());
        assert!(check_domain("https://evil.com/?https://api.ejemplo.com", &allowed).is_err());
    }
}

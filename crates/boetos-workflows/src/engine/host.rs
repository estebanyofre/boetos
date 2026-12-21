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
    pub max_tokens: Option<u32>,
    /// JSON Schema de la respuesta. El motor valida lo que vuelve.
    pub output_schema: Option<Value>,
}

/// Respuesta del modelo.
#[derive(Clone, Debug, PartialEq)]
pub struct LlmReply {
    pub text: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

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
    /// Consulta al modelo. El contenido sale hacia el proveedor configurado.
    async fn llm(&self, key: &str, request: LlmRequest) -> Result<LlmReply, String>;
}

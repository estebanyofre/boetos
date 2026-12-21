//! Lo que el agente puede pedirle al anfitrión fuera del motor de orquestación: leer y
//! cambiar ajustes, y administrar y usar servidores MCP.
//!
//! El orquestador solo conoce este puerto; la implementación real (`desktop_host`) toca
//! los servicios de la app y las pruebas del orquestador usan una falsa. Ninguna operación
//! devuelve secretos ni rutas internas: lo que sale va al modelo como texto.

use async_trait::async_trait;
use boetos_provider::CancellationToken;
use serde_json::Value;

/// Resultado de una acción hacia el anfitrión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Una respuesta de texto para el modelo; la vuelta sigue.
    Done(String),
    /// Un bloque para mostrar a la persona dentro del mensaje (cambio aplicado o propuesta).
    /// Si `cuts` es verdadero la vuelta termina ahí: el modelo sigue cuando la persona decida.
    Block {
        /// Qué le cuenta el orquestador al modelo.
        text: String,
        /// Bloque cercado listo para insertar en el mensaje.
        fence: String,
        cuts: bool,
    },
}

/// Pedido del agente para registrar un servidor MCP, tal cual lo escribió el modelo.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub secrets: Vec<String>,
    pub url: Option<String>,
    pub why: String,
}

/// Puerto del anfitrión hacia ajustes y MCP. Los `Err` son textos en español para el modelo.
#[async_trait]
pub trait AgentHost: Send + Sync {
    /// Ajustes con su valor actual y lo que admiten (todos si `ids` está vacío).
    async fn get_settings(&self, ids: &[String]) -> String;
    /// Cambia un ajuste: lo aplica con un bloque «Deshacer» o lo deja propuesto.
    async fn change_setting(&self, id: &str, value: Value) -> Result<Outcome, String>;
    /// Pide al panel abrir una pestaña de Ajustes.
    fn open_settings(&self, tab: &str) -> String;
    /// Servidores MCP registrados con su estado.
    async fn list_mcp_servers(&self) -> String;
    /// Herramientas MCP que el agente puede usar (de un servidor o de todos).
    async fn list_mcp_tools(&self, server: Option<&str>) -> String;
    /// Propone registrar un servidor; nunca lo registra sin la aprobación de la persona.
    async fn add_mcp_server(&self, request: AddServer) -> Result<Outcome, String>;
    /// Propone quitar un servidor.
    async fn remove_mcp_server(&self, server: &str) -> Result<Outcome, String>;
    /// Propone habilitar o deshabilitar una herramienta.
    async fn set_mcp_tool(
        &self,
        server: &str,
        tool: &str,
        enabled: bool,
    ) -> Result<Outcome, String>;
    /// Llama a una herramienta si la persona dejó «siempre»; si no, propone el permiso.
    async fn call_mcp_tool(
        &self,
        server: &str,
        tool: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String>;
}

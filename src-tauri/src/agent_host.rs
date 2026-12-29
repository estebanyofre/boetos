//! Lo que el agente puede pedirle al anfitrión fuera del motor de orquestación: leer y
//! cambiar ajustes, y administrar y usar servidores MCP.
//!
//! El orquestador solo conoce este puerto; la implementación real (`desktop_host`) toca
//! los servicios de la app y las pruebas del orquestador usan una falsa. Ninguna operación
//! devuelve secretos ni rutas internas: lo que sale va al modelo como texto.

use std::collections::BTreeMap;

use async_trait::async_trait;
use boetos_provider::CancellationToken;
use boetos_tasks::{ApprovalLevel, Message};
use serde_json::Value;

/// Cuánto espera una tarjeta a la persona: una automatización nocturna se decide a la mañana.
pub const CARD_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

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
    pub oauth_scopes: Vec<String>,
    /// Aislamiento de uno local: internet y carpetas. En un remoto no se usan.
    pub internet: bool,
    pub read_folders: Vec<String>,
    pub write_folders: Vec<String>,
    pub why: String,
}

/// Puerto del anfitrión hacia ajustes y MCP. Los `Err` son textos en español para el modelo.
/// `profile` es el perfil efectivo del agente que pide ([`boetos_tasks::capability_profile`]):
/// solo alcanza los servidores asignados a él.
#[async_trait]
pub trait AgentHost: Send + Sync {
    /// Avisa que la propuesta `id` se muestra en el chat `chat`: solo desde ahí se puede decidir.
    /// Un anfitrión que no guarda propuestas no tiene nada que hacer.
    fn place_card(&self, _id: &str, _chat: &str) {}
    /// Ajustes con su valor actual y lo que admiten (todos si `ids` está vacío).
    async fn get_settings(&self, ids: &[String]) -> String;
    /// Cambia un ajuste: lo aplica con un bloque «Deshacer» o lo deja propuesto, según `level`.
    async fn change_setting(
        &self,
        id: &str,
        value: Value,
        level: ApprovalLevel,
    ) -> Result<Outcome, String>;
    /// Pide al panel abrir una pestaña de Ajustes.
    fn open_settings(&self, tab: &str) -> String;
    /// Servidores MCP registrados con su estado.
    async fn list_mcp_servers(&self, profile: &str) -> String;
    /// Herramientas MCP que el agente puede usar (de un servidor o de todos), una por línea.
    /// Con `tool` (nombre exacto) devuelve su ficha completa.
    async fn list_mcp_tools(
        &self,
        profile: &str,
        server: Option<&str>,
        tool: Option<&str>,
    ) -> String;
    /// Registra un servidor o lo propone, según `level`. Si pide claves o iniciar sesión siempre
    /// deja la tarjeta: eso solo lo puede hacer la persona.
    async fn add_mcp_server(
        &self,
        profile: &str,
        request: AddServer,
        level: ApprovalLevel,
    ) -> Result<Outcome, String>;
    /// Quita un servidor o lo propone, según `level`.
    async fn remove_mcp_server(
        &self,
        server: &str,
        level: ApprovalLevel,
    ) -> Result<Outcome, String>;
    /// Propone iniciar sesión en un servidor remoto que la pide.
    async fn sign_in_mcp_server(&self, profile: &str, server: &str) -> Result<Outcome, String>;
    /// Skills que publican los servidores asignados (o el indicado), con su origen.
    async fn list_mcp_skills(&self, profile: &str, server: Option<&str>) -> String;
    /// Entrega una skill, o uno de sus archivos, verificados; si `level` pide permiso y no está
    /// aprobada tal como está, propone aprobarla.
    async fn load_mcp_skill(
        &self,
        profile: &str,
        server: &str,
        uri: &str,
        file: Option<&str>,
        level: ApprovalLevel,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String>;
    /// Habilita o deshabilita una herramienta, o lo propone, según `level`.
    async fn set_mcp_tool(
        &self,
        server: &str,
        tool: &str,
        enabled: bool,
        level: ApprovalLevel,
    ) -> Result<Outcome, String>;
    /// Llama a una herramienta o propone la llamada, según `level`, si solo lee y si la persona
    /// dejó «siempre».
    async fn call_mcp_tool(
        &self,
        profile: &str,
        server: &str,
        tool: &str,
        arguments: Value,
        level: ApprovalLevel,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String>;
    /// Busca componentes del catálogo de workflows. Sin consulta devuelve el
    /// núcleo visible; con `category = Some("template")` devuelve plantillas
    /// completas. Devuelve texto para el modelo, acotado por `limit`.
    async fn find_components(&self, query: &str, category: Option<&str>, limit: u32) -> String;
    /// Ficha completa de un componente (`tipo` o `tipo@versión`).
    async fn describe_component(&self, type_id: &str) -> String;
    /// Valida una definición sin guardarla; devuelve los problemas con su ruta JSON.
    async fn validate_workflow(&self, definition: Value) -> String;
    /// Ensaya un workflow sin efectos: por `id` guardado o por la definición
    /// del pedido (en ese caso queda guardada en borrador). `mocks` fija
    /// salidas de nodos puntuales.
    async fn dry_run_workflow(
        &self,
        id: Option<String>,
        definition: Option<Value>,
        inputs: Option<Value>,
        mocks: BTreeMap<String, Value>,
        cancel: &CancellationToken,
    ) -> String;
    /// Guarda y activa un workflow, o deja la tarjeta de aprobación, según `level`. Un cambio
    /// propuesto sobre uno que ya corre no lo detiene: se guarda recién al aprobarlo.
    async fn propose_workflow(
        &self,
        profile: &str,
        definition: Value,
        summary: &str,
        level: ApprovalLevel,
    ) -> Result<Outcome, String>;
    /// Workflows guardados con su estado, uno por línea.
    async fn list_workflows(&self) -> String;
    /// Ejecuta un workflow activo ahora y espera a que termine; `cancel` lo corta. `Err` si no
    /// arrancó o no terminó bien.
    async fn run_workflow(
        &self,
        id: &str,
        inputs: Option<Value>,
        cancel: &CancellationToken,
    ) -> Result<String, String>;
    /// Historial reciente de un workflow.
    async fn workflow_runs(&self, id: &str, limit: u32) -> String;
    /// Pausa un workflow activo o aprobado; `Err` si no había nada que pausar o falló.
    async fn pause_workflow(&self, id: &str) -> Result<String, String>;
    /// Muestra en vivo un mensaje que se agregó a un chat fuera de una respuesta.
    fn show_message(&self, _message: &Message) {}
}

//! Modelo de un workflow (`boetos.workflow/v1`): qué es, no cómo se ejecuta.
//!
//! Un workflow es un grafo **acíclico** de nodos. Las aristas solo expresan
//! control de flujo (orden y ramas); los datos se leen por nombre desde las
//! expresiones (`nodes.<id>.output`, `inputs.*`, `vars.*`, `state.*`,
//! `trigger.*`, `loop.*`). Los bucles son nodos con un puerto de cuerpo
//! (`flow.for_each`, `flow.while`): el cuerpo es el subgrafo que cuelga de ese
//! puerto y se repite por iteración, así que nunca hace falta una arista de
//! vuelta. Ver [ADR-0008](../../../Docs/adr/0008-workflows.md).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use ts_rs::TS;

/// Identificador del esquema que entiende este crate.
pub const SCHEMA: &str = "boetos.workflow/v1";
/// Tope de nodos por workflow: más allá deja de ser legible y de ser revisable.
pub const MAX_NODES: usize = 200;
/// Tope de aristas por workflow.
pub const MAX_EDGES: usize = 600;
/// Tope de disparadores por workflow.
pub const MAX_TRIGGERS: usize = 10;
/// Profundidad máxima de sub-workflows anidados.
pub const MAX_SUBWORKFLOW_DEPTH: usize = 5;
/// Tamaño máximo de la definición serializada, en bytes.
pub const MAX_DEFINITION_BYTES: usize = 256 * 1024;
/// Largo máximo de los identificadores de workflow, nodo y disparador.
pub const MAX_ID_LEN: usize = 64;

/// Una definición completa. `ui` guarda solo presentación (posiciones del
/// lienzo) y queda fuera del hash de contenido.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Workflow {
    /// Siempre [`SCHEMA`].
    pub schema: String,
    /// Identificador estable: letra o `_` seguidos de letras, dígitos o `_`.
    pub id: String,
    /// Nombre para mostrar.
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// JSON Schema (objeto) de los parámetros de entrada. Vacío = sin entradas.
    #[serde(default)]
    pub inputs: Value,
    /// JSON Schema de lo que devuelve el workflow al terminar.
    #[serde(default)]
    pub outputs: Value,
    /// Sin disparadores solo corre a mano o porque lo invoca el agente.
    #[serde(default)]
    pub triggers: Vec<TriggerDef>,
    #[serde(default)]
    pub concurrency: Concurrency,
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub permissions: Permissions,
    /// Solo presentación (posiciones, colapsados). No cambia el hash.
    #[serde(default)]
    pub ui: Value,
}

/// Un disparador: `kind` es `tipo` o `tipo@versión` de un componente de la
/// categoría `trigger`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct TriggerDef {
    pub id: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub params: Value,
}

/// Un paso del grafo. `kind` es `tipo` o `tipo@versión`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub params: Value,
    /// Duración (`30s`, `5m`, `1h`). Vacío = el tope del motor.
    #[serde(default)]
    pub timeout: Option<String>,
    #[serde(default)]
    pub retry: Option<Retry>,
    #[serde(default)]
    pub on_error: OnError,
    /// Nota libre para quien lea el workflow.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Retry {
    /// Intentos totales (incluido el primero), de 1 a 10.
    pub max: u32,
    #[serde(default)]
    pub backoff: Backoff,
    /// Espera antes del primer reintento (`5s`).
    #[serde(default)]
    pub initial: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Backoff {
    #[default]
    Exponential,
    Fixed,
}

/// Qué pasa si el nodo falla tras agotar sus reintentos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// El run falla.
    #[default]
    Fail,
    /// Sigue por las aristas `success` con salida vacía y el error registrado.
    Continue,
    /// Sigue solo por las aristas `error`.
    Route,
}

/// Arista de control de flujo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Edge {
    pub from: String,
    pub to: String,
    /// Puerto de salida de `from`. Obligatorio si el nodo tiene más de uno.
    #[serde(default)]
    pub port: Option<String>,
    #[serde(default)]
    pub when: EdgeWhen,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "snake_case")]
pub enum EdgeWhen {
    #[default]
    Success,
    Error,
    Always,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Concurrency {
    #[serde(default)]
    pub mode: ConcurrencyMode,
    /// Tope de runs simultáneos o en cola, de 1 a 50.
    #[serde(default = "default_concurrency_max")]
    pub max: u32,
    /// Qué hacer con el disparo que no entra.
    #[serde(default)]
    pub on_exceeded: OnExceeded,
}

fn default_concurrency_max() -> u32 {
    1
}

/// `single` con tope 1: lo que se obtiene si la definición no dice nada.
/// (No se deriva: `#[derive(Default)]` daría `max = 0`, que no es válido.)
impl Default for Concurrency {
    fn default() -> Self {
        Self {
            mode: ConcurrencyMode::default(),
            max: default_concurrency_max(),
            on_exceeded: OnExceeded::default(),
        }
    }
}

/// Qué hace un disparo nuevo cuando ya hay un run en marcha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConcurrencyMode {
    /// Lo ignora y lo registra.
    #[default]
    Single,
    /// Cancela el run en marcha y empieza el nuevo.
    Restart,
    /// Lo encola hasta `max`.
    Queued,
    /// Corre en paralelo hasta `max`.
    Parallel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OnExceeded {
    /// Sin aviso.
    Silent,
    /// Deja constancia en el historial.
    #[default]
    Warn,
}

/// Lo que el workflow declara poder hacer. El motor lo aplica; el nodo no.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Permissions {
    #[serde(default)]
    pub fs: FsPermissions,
    /// Dominios permitidos (`api.ejemplo.com`).
    #[serde(default)]
    pub net: Vec<String>,
    /// Pares `servidor:herramienta`.
    #[serde(default)]
    pub mcp: Vec<String>,
    #[serde(default)]
    pub llm: LlmPermissions,
    // Los dos campos siguientes solo se serializan si tienen algo: así el hash
    // de las definiciones ya aprobadas no cambia.
    /// Leer o escribir el portapapeles.
    #[serde(default, skip_serializing_if = "ClipboardPermissions::is_none")]
    pub clipboard: ClipboardPermissions,
    /// Programas que `app.open` puede abrir, con su ruta absoluta.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    /// Recursos MCP legibles, como `servidor:uri`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_resources: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ClipboardPermissions {
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub write: bool,
}

impl ClipboardPermissions {
    fn is_none(&self) -> bool {
        !self.read && !self.write
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FsPermissions {
    /// Carpetas o archivos legibles.
    #[serde(default)]
    pub read: Vec<String>,
    /// Carpetas o archivos escribibles.
    #[serde(default)]
    pub write: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LlmPermissions {
    /// Tokens máximos por run. 0 = el workflow no puede usar el modelo.
    #[serde(default)]
    #[ts(type = "number")]
    pub max_tokens_per_run: u64,
}

/// Separa `tipo@versión`. Sin `@` la versión es 1.
///
/// Devuelve `None` si la versión no es un entero positivo o falta el tipo.
pub fn split_kind(kind: &str) -> Option<(&str, u32)> {
    let (name, version) = match kind.split_once('@') {
        Some((name, version)) => (name, version.parse::<u32>().ok().filter(|v| *v >= 1)?),
        None => (kind, 1),
    };
    (!name.is_empty()).then_some((name, version))
}

/// ¿Es un identificador seguro para usar en expresiones (`nodes.<id>`)?
pub fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    value.len() <= MAX_ID_LEN
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Workflow {
    /// Hash de contenido (SHA-256 en hexadecimal) sin `ui`.
    ///
    /// Dos definiciones con el mismo comportamiento y distintas posiciones en el
    /// lienzo dan el mismo hash. Las claves salen ordenadas (`serde_json` sin
    /// `preserve_order`), así que el orden de escritura no importa.
    pub fn content_hash(&self) -> String {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Some(map) = value.as_object_mut() {
            map.remove("ui");
        }
        let bytes = serde_json::to_vec(&value).unwrap_or_default();
        Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Tamaño de la definición serializada, para el tope [`MAX_DEFINITION_BYTES`].
    pub fn serialized_len(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |bytes| bytes.len())
    }
}

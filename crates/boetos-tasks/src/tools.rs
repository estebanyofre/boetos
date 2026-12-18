//! Herramientas MCP (fase 5): descripciones, transporte y decisión de ejecución.
//!
//! MCP es una fuente de herramientas, no un mecanismo de autorización. El
//! servidor declara qué ofrece y qué cree que hace cada herramienta, pero esas
//! declaraciones no son de confianza. Quién puede ejecutar qué lo decide el
//! núcleo: la asignación vigente del perfil y la habilitación explícita de la
//! herramienta, comprobadas en el momento de la llamada y no antes. Este módulo
//! fija los datos y la decisión; el transporte stdio vive en [`crate::mcp`] y
//! la pasarela que persiste y audita en [`crate::gateway`].

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// Tope de caracteres del ejecutable de un servidor.
pub const MAX_COMMAND_CHARS: usize = 500;
/// Tope de argumentos que se pasan a un servidor.
pub const MAX_SERVER_ARGS: usize = 64;
/// Tope de caracteres de cada argumento.
pub const MAX_ARG_CHARS: usize = 2000;
/// Tope de caracteres del nombre de una herramienta.
pub const MAX_TOOL_NAME_CHARS: usize = 200;

/// Un servidor MCP local que Boetos lanza y al que habla por stdin y stdout.
///
/// `command` es el ejecutable y `args` sus argumentos, sin la intervención de
/// una shell. El servidor corre con los permisos de la sesión: agregar uno es
/// una decisión de confianza del usuario, no un aislamiento. Los argumentos se
/// guardan en la base local, así que no deben llevar claves ni tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerDefinition {
    /// Ejecutable a lanzar, tal cual se escribe (no se recorta ni se normaliza).
    pub command: String,
    /// Argumentos en orden; cada uno se pasa como un argumento distinto.
    pub args: Vec<String>,
}

/// Por qué una definición de servidor no es lanzable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionError {
    /// Ejecutable vacío o solo espacios.
    BlankCommand,
    /// Ejecutable o argumento con caracteres de control (saltos, NUL…).
    ControlCharacter,
    /// Algún texto supera el tope de caracteres.
    TooLong,
    /// Más argumentos de los admitidos.
    TooManyArgs,
}

impl std::fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BlankCommand => write!(f, "el ejecutable del servidor está vacío"),
            Self::ControlCharacter => {
                write!(f, "la definición del servidor tiene caracteres de control")
            }
            Self::TooLong => write!(f, "la definición del servidor supera el tamaño admitido"),
            Self::TooManyArgs => write!(f, "el servidor tiene demasiados argumentos"),
        }
    }
}

impl std::error::Error for DefinitionError {}

impl McpServerDefinition {
    /// Comprueba que la definición tenga forma de comando lanzable: ejecutable
    /// no vacío, sin caracteres de control y dentro de los topes. Devuelve el
    /// primer incumplimiento en ese orden; el llamador lo trata como entrada
    /// inválida y no guarda nada.
    pub fn validate(&self) -> Result<(), DefinitionError> {
        let bounded = |text: &str, limit: usize| {
            text.chars().count() <= limit && !text.chars().any(char::is_control)
        };
        if self.command.trim().is_empty() {
            return Err(DefinitionError::BlankCommand);
        }
        if self.command.chars().any(char::is_control) {
            return Err(DefinitionError::ControlCharacter);
        }
        if !bounded(&self.command, MAX_COMMAND_CHARS) {
            return Err(DefinitionError::TooLong);
        }
        if self.args.len() > MAX_SERVER_ARGS {
            return Err(DefinitionError::TooManyArgs);
        }
        if self
            .args
            .iter()
            .any(|arg| arg.chars().any(char::is_control))
        {
            return Err(DefinitionError::ControlCharacter);
        }
        if self
            .args
            .iter()
            .any(|arg| arg.chars().count() > MAX_ARG_CHARS)
        {
            return Err(DefinitionError::TooLong);
        }
        Ok(())
    }
}

/// Lo que el servidor declara sobre una herramienta. Es una pista, no una
/// garantía: el servidor puede equivocarse o mentir, así que nunca reemplaza
/// la habilitación explícita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolAnnotations {
    /// Declara que la herramienta no modifica su entorno.
    #[serde(rename = "readOnlyHint")]
    pub read_only: bool,
    /// Declara que la herramienta puede tener efectos destructivos.
    #[serde(rename = "destructiveHint")]
    pub destructive: bool,
    /// Declara que repetir la llamada con los mismos argumentos no cambia el resultado.
    #[serde(rename = "idempotentHint")]
    pub idempotent: bool,
    /// Declara que la herramienta habla con el mundo exterior.
    #[serde(rename = "openWorldHint")]
    pub open_world: bool,
}

impl Default for ToolAnnotations {
    /// Lo que el servidor no declara cuenta como peligroso y de mundo abierto.
    fn default() -> Self {
        Self {
            read_only: false,
            destructive: true,
            idempotent: false,
            open_world: true,
        }
    }
}

/// Una herramienta tal como la anuncia el servidor en `tools/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    /// Identificador con el que se pide la ejecución.
    pub name: String,
    /// Descripción para el usuario; vacía si el servidor no la da.
    #[serde(default)]
    pub description: String,
    /// Esquema JSON de los argumentos, tal cual lo declara el servidor.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// Pistas declaradas por el servidor.
    #[serde(default)]
    pub annotations: ToolAnnotations,
}

/// Nombre admisible para guardar: no vacío, sin caracteres de control y
/// dentro del tope de caracteres. No se recorta ni se normaliza.
pub fn is_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_TOOL_NAME_CHARS
        && !name.chars().any(char::is_control)
}

/// Un bloque del resultado de una herramienta. Solo el texto se interpreta;
/// los demás se conservan como dato, sin cargarlos ni abrirlos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Bloque `text` del protocolo.
    Text {
        /// Contenido de texto, que se muestra tal cual y nunca como HTML.
        text: String,
    },
    /// Cualquier otro bloque (imagen, recurso, audio…), conservado sin interpretar.
    Other {
        /// Tipo declarado por el servidor (`image`, `resource`…).
        kind: String,
        /// Resto del bloque, sin interpretar.
        #[serde(flatten)]
        data: Value,
    },
}

/// Resultado de `tools/call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutcome {
    /// El servidor informó que la herramienta falló; el motivo viaja en `content`.
    pub is_error: bool,
    /// Bloques devueltos, en el orden del servidor.
    pub content: Vec<ToolContent>,
}

impl ToolOutcome {
    /// Une los bloques de texto con saltos de línea; descarta los demás.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|block| match block {
                ToolContent::Text { text } => Some(text.as_str()),
                ToolContent::Other { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Por qué no se pudo hablar con un servidor MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// No se pudo lanzar el ejecutable (ruta, permisos, formato).
    Spawn(String),
    /// El servidor cerró el canal o respondió algo que no es MCP.
    Protocol(String),
    /// El servidor rechazó la petición con un error JSON-RPC.
    Remote {
        /// Código de error informado por el servidor.
        code: i64,
        /// Mensaje informado por el servidor.
        message: String,
    },
    /// La operación no terminó dentro del plazo.
    Timeout,
    /// La operación se detuvo por cancelación.
    Cancelled,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(detail) => write!(f, "no se pudo lanzar el servidor MCP: {detail}"),
            Self::Protocol(detail) => {
                write!(f, "el servidor MCP respondió algo inválido: {detail}")
            }
            Self::Remote { code, message } => {
                write!(
                    f,
                    "el servidor MCP rechazó la operación ({code}): {message}"
                )
            }
            Self::Timeout => write!(f, "el servidor MCP no respondió a tiempo"),
            Self::Cancelled => write!(f, "la operación con el servidor MCP se canceló"),
        }
    }
}

impl std::error::Error for TransportError {}

/// Puerto hacia los servidores MCP.
///
/// Cada operación recibe la definición persistida y gestiona su propio proceso.
/// Las implementaciones deben respetar la cancelación, acotar el tiempo de cada
/// operación, limitar el tamaño de lo que leen y cerrar el proceso al terminar,
/// incluso si se suelta el futuro. Los errores salen como [`TransportError`];
/// nunca como pánico.
#[async_trait]
pub trait ToolTransport: Send + Sync {
    /// Pide al servidor su catálogo con `tools/list` y devuelve las herramientas
    /// que ofrece, sin filtrar ni ordenar.
    async fn list_tools(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, TransportError>;

    /// Ejecuta `tool` con `arguments` mediante `tools/call`. Un error informado
    /// por la herramienta no es un error de transporte: llega como
    /// [`ToolOutcome`] con `is_error = true`.
    async fn call_tool(
        &self,
        server: &McpServerDefinition,
        tool: &str,
        arguments: &Value,
        cancel: &CancellationToken,
    ) -> Result<ToolOutcome, TransportError>;
}

/// Lo que el núcleo sabe de una petición justo antes de ejecutarla. Todos los
/// campos se consultan en ese momento: nada autorizado antes cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolGrant {
    /// El perfil existe y está vigente (no vencido y con modelo vigente).
    pub profile_current: bool,
    /// El servidor sigue asignado al perfil; una revocación lo pone en `false` al instante.
    pub assigned: bool,
    /// La herramienta fue habilitada explícitamente en ese servidor.
    pub enabled: bool,
    /// El servidor la declara de solo lectura (pista no confiable).
    pub read_only: bool,
}

/// Resolución de una petición de ejecución.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolVerdict {
    /// Puede ejecutarse: todo está vigente y la herramienta se declara de solo lectura.
    Allow,
    /// Está habilitada, pero no se declara de solo lectura: exige confirmación
    /// explícita del usuario para esos argumentos.
    NeedsApproval,
    /// No se ejecuta bajo ninguna aprobación.
    Deny(ToolDenial),
}

/// Por qué una petición no llega a ejecutarse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolDenial {
    /// El perfil no existe, venció o su modelo dejó de estar vigente.
    ProfileNotCurrent,
    /// El servidor no está asignado al perfil, o la asignación se revocó.
    NotAssigned,
    /// La herramienta no fue habilitada, o se deshabilitó.
    ToolDisabled,
}

impl std::fmt::Display for ToolDenial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProfileNotCurrent => write!(f, "el perfil no está vigente"),
            Self::NotAssigned => write!(f, "el servidor no está asignado a este perfil"),
            Self::ToolDisabled => write!(f, "la herramienta no está habilitada"),
        }
    }
}

/// Decide una petición contra lo vigente. El orden importa y es cerrado: perfil,
/// asignación y habilitación se exigen siempre; solo entonces la pista de solo
/// lectura evita pedir confirmación. Un estado falso anterior nunca se compensa
/// con uno posterior.
pub fn decide(grant: &ToolGrant) -> ToolVerdict {
    if !grant.profile_current {
        ToolVerdict::Deny(ToolDenial::ProfileNotCurrent)
    } else if !grant.assigned {
        ToolVerdict::Deny(ToolDenial::NotAssigned)
    } else if !grant.enabled {
        ToolVerdict::Deny(ToolDenial::ToolDisabled)
    } else if grant.read_only {
        ToolVerdict::Allow
    } else {
        ToolVerdict::NeedsApproval
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_grant_is_denied_before_any_hint_is_consulted() {
        let full = ToolGrant {
            profile_current: true,
            assigned: true,
            enabled: true,
            read_only: true,
        };
        assert_eq!(decide(&full), ToolVerdict::Allow);
        // La pista de solo lectura nunca compensa un permiso faltante.
        for (grant, denial) in [
            (
                ToolGrant {
                    profile_current: false,
                    ..full
                },
                ToolDenial::ProfileNotCurrent,
            ),
            (
                ToolGrant {
                    assigned: false,
                    ..full
                },
                ToolDenial::NotAssigned,
            ),
            (
                ToolGrant {
                    enabled: false,
                    ..full
                },
                ToolDenial::ToolDisabled,
            ),
        ] {
            assert_eq!(decide(&grant), ToolVerdict::Deny(denial));
        }
    }

    #[test]
    fn an_enabled_tool_that_is_not_read_only_needs_approval() {
        assert_eq!(
            decide(&ToolGrant {
                read_only: false,
                ..ToolGrant {
                    profile_current: true,
                    assigned: true,
                    enabled: true,
                    read_only: false,
                }
            }),
            ToolVerdict::NeedsApproval
        );
    }

    #[test]
    fn definitions_are_bounded_and_carry_no_control_characters() {
        let valid = McpServerDefinition {
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "@modelcontextprotocol/server-everything".into(),
            ],
        };
        assert_eq!(valid.validate(), Ok(()));
        for (definition, error) in [
            (
                McpServerDefinition {
                    command: "   ".into(),
                    args: vec![],
                },
                DefinitionError::BlankCommand,
            ),
            (
                McpServerDefinition {
                    command: "npx\n".into(),
                    args: vec![],
                },
                DefinitionError::ControlCharacter,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["a\0b".into()],
                },
                DefinitionError::ControlCharacter,
            ),
            (
                McpServerDefinition {
                    command: "x".repeat(MAX_COMMAND_CHARS + 1),
                    args: vec![],
                },
                DefinitionError::TooLong,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["x".repeat(MAX_ARG_CHARS + 1)],
                },
                DefinitionError::TooLong,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["-y".into(); MAX_SERVER_ARGS + 1],
                },
                DefinitionError::TooManyArgs,
            ),
        ] {
            assert_eq!(definition.validate(), Err(error), "{definition:?}");
        }
    }

    #[test]
    fn absent_annotations_are_treated_as_unsafe() {
        let unannotated: ToolAnnotations = serde_json::from_str("{}").unwrap();
        assert_eq!(unannotated, ToolAnnotations::default());
        assert!(unannotated.destructive && unannotated.open_world);
        let declared: ToolAnnotations = serde_json::from_str(
            r#"{"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true}"#,
        )
        .unwrap();
        assert!(declared.read_only && declared.idempotent && !declared.destructive);
        // `openWorldHint` sigue ausente: cuenta como verdadero.
        assert!(declared.open_world);
    }

    #[test]
    fn descriptors_keep_the_schema_and_merge_text_blocks() {
        let tool: ToolDescriptor = serde_json::from_value(serde_json::json!({
            "name": "read_file",
            "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}
        }))
        .unwrap();
        assert_eq!(tool.name, "read_file");
        assert!(tool.description.is_empty());
        assert_eq!(tool.input_schema["properties"]["path"]["type"], "string");
        let outcome = ToolOutcome {
            is_error: false,
            content: vec![
                ToolContent::Text {
                    text: "primero".into(),
                },
                ToolContent::Other {
                    kind: "image".into(),
                    data: serde_json::json!({"mimeType": "image/png"}),
                },
                ToolContent::Text {
                    text: "segundo".into(),
                },
            ],
        };
        assert_eq!(outcome.text(), "primero\nsegundo");
        // El bloque ajeno se conserva como dato y vuelve a serializar su tipo.
        let encoded = serde_json::to_value(&outcome).unwrap();
        assert_eq!(encoded["content"][1]["type"], "other");
        assert_eq!(encoded["content"][1]["kind"], "image");
    }

    #[test]
    fn tool_names_are_not_normalized() {
        assert!(is_tool_name("read_file"));
        assert!(is_tool_name(&"é".repeat(MAX_TOOL_NAME_CHARS)));
        for invalid in ["", &"x".repeat(MAX_TOOL_NAME_CHARS + 1), "read file\n"] {
            assert!(!is_tool_name(invalid), "{invalid:?}");
        }
    }
}

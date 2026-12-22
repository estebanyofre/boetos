//! Proyectos y trabajos de terminal.
//!
//! Un proyecto es una carpeta registrada por la persona. Un trabajo de
//! terminal lanza una herramienta externa de la lista cerrada [`CliTool`]
//! con el cwd en esa carpeta y un único argumento de texto (el pedido), sin
//! intérprete de comandos de por medio.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Origin;

/// Tope de caracteres del pedido a una herramienta.
pub const MAX_CLI_PROMPT_CHARS: usize = 8_000;
/// Cola de salida que se conserva por trabajo.
pub const MAX_CLI_OUTPUT_CHARS: usize = 20_000;

/// Herramientas externas permitidas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliTool {
    Codex,
    Claude,
    OpenCode,
}

impl CliTool {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::OpenCode];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::OpenCode => "opencode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.as_str() == value)
    }

    /// Nombre del ejecutable que se busca en el `PATH`.
    pub fn program(self) -> &'static str {
        self.as_str()
    }

    /// Argumentos del modo no interactivo de cada herramienta; el pedido va
    /// como un solo elemento, nunca interpretado por un shell.
    ///
    /// Claude va sin los ajustes ni los MCP del repositorio: con `-p` ejecuta
    /// los hooks de `.claude/settings.json` y arranca los servidores de
    /// `.mcp.json` sin pedir nada, así que solo lee los ajustes de la persona
    /// (tampoco su `CLAUDE.md` del proyecto). `--strict-mcp-config` deja además
    /// fuera sus MCP propios. El `--` impide que un pedido que empiece con `-`
    /// se lea como opción y vuelva a habilitarlos.
    ///
    /// OpenCode arranca los MCP y ejecuta los plugins del repositorio: se le
    /// apaga la configuración de proyecto con [`Self::env`], que solo respeta
    /// con un servidor propio (`--standalone`, OpenCode 2.x). Tampoco lee así su
    /// `AGENTS.md`. Codex ya la ignora en carpetas no confiadas.
    pub fn args(self, prompt: &str) -> Vec<String> {
        match self {
            Self::Codex => vec!["exec".into(), "--".into(), prompt.into()],
            Self::Claude => [
                "-p",
                "--setting-sources",
                "user",
                "--strict-mcp-config",
                "--",
                prompt,
            ]
            .map(Into::into)
            .into(),
            Self::OpenCode => ["run", "--standalone", "--", prompt].map(Into::into).into(),
        }
    }

    /// Variables de entorno que se agregan a las heredadas al lanzar la herramienta.
    pub fn env(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Codex | Self::Claude => &[],
            Self::OpenCode => &[("OPENCODE_DISABLE_PROJECT_CONFIG", "1")],
        }
    }
}

/// Carpeta de trabajo registrada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: u64,
}

/// Estado de un trabajo de terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliState {
    /// Propuesto por un agente; espera aprobación.
    Pending,
    /// Aprobado, todavía sin proceso.
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl CliState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => Self::Pending,
            "queued" => Self::Queued,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// Trabajo de terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliJob {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub project_path: String,
    pub tool: CliTool,
    pub prompt: String,
    pub state: CliState,
    pub origin: Origin,
    pub exit_code: Option<i32>,
    /// Cola de la salida combinada (stdout y stderr).
    pub output: String,
    /// Sin salida durante el plazo de vigilancia.
    pub stalled: bool,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub last_output_at: Option<u64>,
    pub finished_at: Option<u64>,
}

/// Valida un nombre de proyecto (no vacío, hasta 60 caracteres, sin control).
pub fn is_project_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= 60 && !name.chars().any(char::is_control)
}

/// Normaliza la ruta de un proyecto: absoluta, sin NUL y existente como
/// carpeta. Devuelve la ruta canónica o `None`.
pub fn project_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\0') || !Path::new(raw).is_absolute() {
        return None;
    }
    let canonical = std::fs::canonicalize(raw).ok()?;
    canonical.is_dir().then_some(canonical)
}

/// Quita el prefijo `\\?\` que Windows agrega a las rutas canónicas.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_have_fixed_non_interactive_arguments() {
        // El pedido va último y tras `--`: ni siquiera uno que parezca una opción
        // puede volver a cargar la configuración del repositorio.
        assert_eq!(
            CliTool::Claude.args("--settings=x.json"),
            [
                "-p",
                "--setting-sources",
                "user",
                "--strict-mcp-config",
                "--",
                "--settings=x.json"
            ]
        );
        assert_eq!(
            CliTool::Codex.args("a; rm -rf /"),
            ["exec", "--", "a; rm -rf /"]
        );
        assert_eq!(
            CliTool::OpenCode.args("--auto"),
            ["run", "--standalone", "--", "--auto"]
        );
        assert_eq!(
            CliTool::OpenCode.env(),
            [("OPENCODE_DISABLE_PROJECT_CONFIG", "1")]
        );
        assert_eq!(CliTool::parse("bash"), None);
        assert_eq!(CliTool::parse("opencode"), Some(CliTool::OpenCode));
    }

    #[test]
    fn project_paths_must_be_existing_absolute_folders() {
        let dir = std::env::temp_dir();
        assert!(project_path(&dir.to_string_lossy()).is_some());
        assert!(project_path("relativa/carpeta").is_none());
        assert!(project_path("").is_none());
        let file = dir.join(format!("boetos-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&file, "x").unwrap();
        assert!(
            project_path(&file.to_string_lossy()).is_none(),
            "un archivo no es proyecto"
        );
        std::fs::remove_file(file).unwrap();
        assert!(project_path(&dir.join("no-existe-boetos").to_string_lossy()).is_none());
    }

    #[test]
    fn project_names_are_checked() {
        assert!(is_project_name(" Mi app "));
        assert!(!is_project_name("  "));
        assert!(!is_project_name(&"x".repeat(61)));
    }
}

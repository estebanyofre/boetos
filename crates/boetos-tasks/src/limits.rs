//! Consumo del modelo, topes por ejecución y conteo del historial vencido.
use serde::Serialize;

use crate::RepositoryError;

/// Tope de tiempo y de tokens de una ejecución o de una respuesta del chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLimits {
    /// Segundos desde que empieza a trabajar; la espera en cola no cuenta.
    pub max_secs: u64,
    /// Tokens de entrada más salida, sumando todas sus llamadas al modelo.
    pub max_tokens: u64,
}

impl Default for RunLimits {
    /// 30 minutos y un millón de tokens: corta lo desbocado sin molestar al trabajo largo.
    fn default() -> Self {
        Self {
            max_secs: 30 * 60,
            max_tokens: 1_000_000,
        }
    }
}

impl RunLimits {
    /// # Errors
    /// `InvalidInput` si alguno es cero: una ejecución siempre tiene tope.
    pub(crate) fn validate(self) -> Result<(), RepositoryError> {
        if self.max_secs == 0 || self.max_tokens == 0 {
            return Err(RepositoryError::InvalidInput);
        }
        Ok(())
    }
}

/// Lo que consumieron una o varias llamadas al mismo modelo.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelUsage {
    /// Familia del proveedor (`openai`, `gemini`…).
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Alguna llamada no informó su uso y se calculó por el largo del texto.
    pub estimated: bool,
}

impl ModelUsage {
    pub fn total(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// Cuánto historial terminado hay, o se borró, por tipo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct HistoryCount {
    pub tasks: u64,
    /// Ejecuciones de agentes, con sus pasos.
    pub runs: u64,
    /// Llamadas a herramientas MCP de la auditoría.
    pub tool_calls: u64,
    /// Ejecuciones de workflows, con sus pasos.
    pub workflow_runs: u64,
    /// Recordatorios ya avisados o perdidos.
    pub reminders: u64,
}

impl HistoryCount {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl std::ops::AddAssign for HistoryCount {
    fn add_assign(&mut self, other: Self) {
        self.tasks += other.tasks;
        self.runs += other.runs;
        self.tool_calls += other.tool_calls;
        self.workflow_runs += other.workflow_runs;
        self.reminders += other.reminders;
    }
}

/// Instante Unix en segundos con el formato de las fechas de tareas (RFC 3339 UTC), para
/// compararlo con ellas. Un valor fuera de rango da el principio de la época: no vence nada.
pub fn utc_from_secs(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

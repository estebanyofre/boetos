//! Registro de ejecuciones: el puerto que el motor usa para guardar runs y
//! pasos, y una implementación en memoria para pruebas.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::repository::StoreError;

/// Estado de un run. `Queued` y `Running` son los «vivos».
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Esperando su turno por la concurrencia `queued`.
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    /// La app se cerró con el run en marcha. Se puede reintentar.
    Interrupted,
    /// Un disparo que no entró (concurrencia o tope diario); no corrió.
    Ignored,
    /// Detenido en un `human.*`; sobrevive a un reinicio.
    WaitingForHuman,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
            Self::Ignored => "ignored",
            Self::WaitingForHuman => "waiting_for_human",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Queued,
            Self::Running,
            Self::Completed,
            Self::Failed,
            Self::Cancelled,
            Self::Interrupted,
            Self::Ignored,
            Self::WaitingForHuman,
        ]
        .into_iter()
        .find(|state| state.as_str() == value)
    }

    /// ¿Sigue en marcha o esperando?
    pub fn is_live(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::WaitingForHuman)
    }
}

/// Qué pasó con un paso.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Efecto reservado antes de llamar al host; no se sabe si ocurrió tras un corte.
    Running,
    Completed,
    Failed,
    /// Ninguna arista tomada llegó a este nodo.
    Skipped,
    /// Ejecución en seco: no hizo nada, dice qué habría hecho.
    Simulated,
    /// Se reutilizó la salida de un run anterior (reintento).
    Reused,
    Cancelled,
    /// Esperando la respuesta de la persona.
    Waiting,
}

impl StepState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Simulated => "simulated",
            Self::Reused => "reused",
            Self::Cancelled => "cancelled",
            Self::Waiting => "waiting",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Running,
            Self::Completed,
            Self::Failed,
            Self::Skipped,
            Self::Simulated,
            Self::Reused,
            Self::Cancelled,
            Self::Waiting,
        ]
        .into_iter()
        .find(|state| state.as_str() == value)
    }
}

/// Una ejecución de un workflow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct RunRecord {
    pub id: String,
    pub workflow_id: String,
    /// Versión con la que corrió.
    pub version: u32,
    /// Hash de contenido de esa versión.
    pub hash: String,
    /// `manual`, `agent`, `schedule`, `hook`, `poll`, `sub_workflow`…
    pub trigger_kind: String,
    pub state: RunState,
    pub dry_run: bool,
    pub inputs: Value,
    /// Lo que el disparador aportó (`trigger.*`).
    pub trigger: Value,
    pub output: Value,
    pub error: Option<String>,
    /// Segundos Unix.
    #[ts(type = "number")]
    pub started_at: u64,
    #[ts(type = "number | null")]
    pub ended_at: Option<u64>,
    #[ts(type = "number")]
    pub duration_ms: u64,
    #[ts(type = "number")]
    pub tokens: u64,
    /// Run del que este es un reintento.
    pub resumed_from: Option<String>,
}

/// Un intento de un nodo dentro de un run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct StepRecord {
    pub run_id: String,
    /// Orden de registro dentro del run.
    pub seq: u32,
    /// Camino único: `nodo`, `cada[2]/decir` (dentro de un bucle) o
    /// `llamar/nodo` (dentro de un sub-workflow).
    pub path: String,
    pub node_id: String,
    pub node_type: String,
    pub attempt: u32,
    pub state: StepState,
    /// Parámetros ya evaluados, recortados.
    pub input: Value,
    /// Salida, recortada.
    pub output: Value,
    pub error: Option<String>,
    /// Puertos de salida por los que siguió.
    pub ports: Vec<String>,
    #[ts(type = "number")]
    pub started_at: u64,
    #[ts(type = "number")]
    pub duration_ms: u64,
    #[ts(type = "number")]
    pub tokens: u64,
    /// La salida viene de una fuente no confiable (LLM, contenido externo).
    pub untrusted: bool,
    /// Explicación breve: qué habría hecho (en seco) o de dónde se reutilizó.
    pub note: Option<String>,
    /// `run:path:intento`, para que un efecto externo no se repita.
    pub idempotency_key: String,
}

/// Uso acumulado de un workflow en una ventana de tiempo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub runs: u32,
    pub tokens: u64,
}

/// Admission for one model call; all counts are tokens, `at` is Unix seconds.
#[derive(Clone, Debug)]
pub struct TokenRequest {
    pub key: String,
    pub run_id: String,
    pub at: u64,
    pub input: u64,
    pub max_output: u32,
    /// Con menos salida disponible que esto no se admite (uno como mínimo).
    pub min_output: u32,
    pub run_limit: u64,
    pub daily_limit: u64,
}

impl TokenRequest {
    /// Start of the rolling daily window containing this call.
    pub fn since(&self) -> u64 {
        self.at.saturating_sub(24 * 3600)
    }

    /// Returns the output cap after reserving input, or the limiting budget's error.
    pub fn output_for(&self, run_tokens: u64, daily_tokens: u64) -> Result<u32, String> {
        let run_left = self.run_limit.saturating_sub(run_tokens);
        if run_left <= self.input {
            return Err(format!(
                "no alcanza el presupuesto de {} tokens del run",
                self.run_limit
            ));
        }
        let daily_left = self.daily_limit.saturating_sub(daily_tokens);
        if daily_left <= self.input {
            return Err("no alcanza el tope diario de tokens".into());
        }
        let output = (run_left.min(daily_left) - self.input).min(u64::from(self.max_output));
        u32::try_from(output)
            .ok()
            .filter(|&cap| cap >= self.min_output.max(1))
            .ok_or_else(|| "el tope de salida debe ser mayor que cero".into())
    }
}

/// Almacén de runs, pasos y estado persistente de los workflows.
#[async_trait]
pub trait RunStore: Send + Sync {
    async fn create_run(&self, run: &RunRecord) -> Result<(), StoreError>;
    async fn update_run(&self, run: &RunRecord) -> Result<(), StoreError>;
    async fn get_run(&self, id: &str) -> Result<Option<RunRecord>, StoreError>;
    /// Más nuevos primero.
    async fn list_runs(&self, workflow_id: &str, limit: u32) -> Result<Vec<RunRecord>, StoreError>;
    /// Registra un intento o actualiza su resultado, conservando el orden inicial.
    async fn append_step(&self, step: &StepRecord) -> Result<(), StoreError>;
    /// Under one writer lock, tests both budgets and persists the full charge before
    /// returning the allowed output tokens. The inner error is an admission denial.
    async fn reserve_tokens(
        &self,
        request: TokenRequest,
    ) -> Result<Result<u32, String>, StoreError>;
    /// Replaces a reservation with confirmed tokens (zero if never sent; more than reserved
    /// only when the provider could not be capped). Unknown
    /// consumption needs no settlement: the full reservation already counts.
    async fn settle_tokens(&self, key: &str, confirmed: u64) -> Result<(), StoreError>;
    /// En orden de registro.
    async fn steps(&self, run_id: &str) -> Result<Vec<StepRecord>, StoreError>;
    async fn state_all(&self, workflow_id: &str) -> Result<BTreeMap<String, Value>, StoreError>;
    async fn state_set(
        &self,
        workflow_id: &str,
        key: &str,
        value: &Value,
        now: u64,
    ) -> Result<(), StoreError>;
    /// Runs detenidos esperando a la persona, los más viejos primero.
    async fn list_waiting(&self) -> Result<Vec<RunRecord>, StoreError>;
    /// Pasa a `Interrupted` todo run en cola o en marcha (la app se reinició);
    /// los que esperan a la persona se quedan. Devuelve cuántos.
    async fn interrupt_live(&self, now: u64) -> Result<u64, StoreError>;
    /// Real runs started since `since`, and call charges admitted since `since`.
    async fn usage_since(&self, workflow_id: &str, since: u64) -> Result<Usage, StoreError>;
}

/// Implementación en memoria: para pruebas.
#[derive(Default)]
pub struct MemoryRunStore {
    inner: Mutex<MemoryInner>,
}

#[derive(Default)]
struct MemoryInner {
    runs: Vec<RunRecord>,
    steps: Vec<StepRecord>,
    state: HashMap<String, BTreeMap<String, Value>>,
    charges: HashMap<String, TokenCharge>,
}

struct TokenCharge {
    run_id: String,
    at: u64,
    tokens: u64,
    settled: bool,
}

impl MemoryInner {
    /// Computes the same sliding-window usage as SQLite, including legacy seeded totals.
    fn usage(&self, workflow_id: &str, since: u64) -> Usage {
        let mut usage = Usage::default();
        for run in self.runs.iter().filter(|run| {
            run.workflow_id == workflow_id && !run.dry_run && run.state != RunState::Ignored
        }) {
            let mut metered = 0;
            for charge in self
                .charges
                .values()
                .filter(|charge| charge.run_id == run.id)
            {
                metered += charge.tokens;
                if charge.at >= since {
                    usage.tokens += charge.tokens;
                }
            }
            if run.started_at >= since {
                usage.runs += 1;
                usage.tokens += run.tokens.saturating_sub(metered);
            }
        }
        usage
    }
}

impl MemoryRunStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, MemoryInner>, StoreError> {
        self.inner
            .lock()
            .map_err(|_| StoreError::Storage("lock envenenado".into()))
    }
}

#[async_trait]
impl RunStore for MemoryRunStore {
    async fn create_run(&self, run: &RunRecord) -> Result<(), StoreError> {
        self.lock()?.runs.push(run.clone());
        Ok(())
    }

    async fn update_run(&self, run: &RunRecord) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        let has_charges = inner.charges.values().any(|charge| charge.run_id == run.id);
        let slot = inner
            .runs
            .iter_mut()
            .find(|existing| existing.id == run.id)
            .ok_or(StoreError::NotFound)?;
        let tokens = if has_charges { slot.tokens } else { run.tokens };
        *slot = RunRecord {
            tokens,
            ..run.clone()
        };
        Ok(())
    }

    async fn get_run(&self, id: &str) -> Result<Option<RunRecord>, StoreError> {
        Ok(self.lock()?.runs.iter().find(|run| run.id == id).cloned())
    }

    async fn list_runs(&self, workflow_id: &str, limit: u32) -> Result<Vec<RunRecord>, StoreError> {
        Ok(self
            .lock()?
            .runs
            .iter()
            .rev()
            .filter(|run| run.workflow_id == workflow_id)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn append_step(&self, step: &StepRecord) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        if let Some(previous) = inner.steps.iter_mut().find(|previous| {
            previous.run_id == step.run_id
                && previous.path == step.path
                && previous.attempt == step.attempt
        }) {
            let seq = previous.seq;
            *previous = step.clone();
            previous.seq = seq;
        } else {
            inner.steps.push(step.clone());
        }
        Ok(())
    }

    async fn reserve_tokens(
        &self,
        request: TokenRequest,
    ) -> Result<Result<u32, String>, StoreError> {
        let mut inner = self.lock()?;
        if inner.charges.contains_key(&request.key) {
            return Err(StoreError::Storage("la reserva de tokens ya existe".into()));
        }
        let index = inner
            .runs
            .iter()
            .position(|run| run.id == request.run_id)
            .ok_or(StoreError::NotFound)?;
        let run = &inner.runs[index];
        if !run.state.is_live() || run.dry_run {
            return Err(StoreError::NotFound);
        }
        let daily = inner.usage(&run.workflow_id, request.since()).tokens;
        let cap = match request.output_for(run.tokens, daily) {
            Ok(cap) => cap,
            Err(denial) => return Ok(Err(denial)),
        };
        let tokens = request.input + u64::from(cap);
        inner.runs[index].tokens += tokens;
        inner.charges.insert(
            request.key,
            TokenCharge {
                run_id: request.run_id,
                at: request.at,
                tokens,
                settled: false,
            },
        );
        Ok(Ok(cap))
    }

    async fn settle_tokens(&self, key: &str, confirmed: u64) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        let charge = inner.charges.get_mut(key).ok_or(StoreError::NotFound)?;
        if charge.settled {
            return Ok(());
        }
        let reserved = charge.tokens;
        let run_id = charge.run_id.clone();
        charge.tokens = confirmed;
        charge.settled = true;
        let run = inner
            .runs
            .iter_mut()
            .find(|run| run.id == run_id)
            .ok_or(StoreError::NotFound)?;
        run.tokens = run.tokens.saturating_sub(reserved) + confirmed;
        Ok(())
    }

    async fn steps(&self, run_id: &str) -> Result<Vec<StepRecord>, StoreError> {
        let mut steps: Vec<StepRecord> = self
            .lock()?
            .steps
            .iter()
            .filter(|step| step.run_id == run_id)
            .cloned()
            .collect();
        steps.sort_by_key(|step| step.seq);
        Ok(steps)
    }

    async fn state_all(&self, workflow_id: &str) -> Result<BTreeMap<String, Value>, StoreError> {
        Ok(self
            .lock()?
            .state
            .get(workflow_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn state_set(
        &self,
        workflow_id: &str,
        key: &str,
        value: &Value,
        _now: u64,
    ) -> Result<(), StoreError> {
        self.lock()?
            .state
            .entry(workflow_id.to_owned())
            .or_default()
            .insert(key.to_owned(), value.clone());
        Ok(())
    }

    async fn list_waiting(&self) -> Result<Vec<RunRecord>, StoreError> {
        Ok(self
            .lock()?
            .runs
            .iter()
            .filter(|run| run.state == RunState::WaitingForHuman)
            .cloned()
            .collect())
    }

    async fn interrupt_live(&self, now: u64) -> Result<u64, StoreError> {
        let mut count = 0;
        for run in &mut self.lock()?.runs {
            if matches!(run.state, RunState::Queued | RunState::Running) {
                run.state = RunState::Interrupted;
                run.ended_at = Some(now);
                count += 1;
            }
        }
        Ok(count)
    }

    async fn usage_since(&self, workflow_id: &str, since: u64) -> Result<Usage, StoreError> {
        Ok(self.lock()?.usage(workflow_id, since))
    }
}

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
    /// Persiste el consumo acumulado del run antes de admitir otra llamada al proveedor.
    async fn set_tokens(&self, run_id: &str, tokens: u64) -> Result<(), StoreError>;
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
    /// Runs reales (no en seco, no ignorados) iniciados desde `since`.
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
        let slot = inner
            .runs
            .iter_mut()
            .find(|existing| existing.id == run.id)
            .ok_or(StoreError::NotFound)?;
        *slot = run.clone();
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

    async fn set_tokens(&self, run_id: &str, tokens: u64) -> Result<(), StoreError> {
        let mut inner = self.lock()?;
        let run = inner
            .runs
            .iter_mut()
            .find(|run| run.id == run_id)
            .ok_or(StoreError::NotFound)?;
        run.tokens = tokens;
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
        let inner = self.lock()?;
        let mut usage = Usage::default();
        for run in inner.runs.iter().filter(|run| {
            run.workflow_id == workflow_id
                && !run.dry_run
                && run.state != RunState::Ignored
                && run.started_at >= since
        }) {
            usage.runs += 1;
            usage.tokens += run.tokens;
        }
        Ok(usage)
    }
}

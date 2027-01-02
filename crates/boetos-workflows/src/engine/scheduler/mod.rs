//! Planificador de disparos automáticos de workflows: `trigger.schedule`,
//! `trigger.interval`, `trigger.poll` y `trigger.hook`.
//!
//! Convive con el de `agent_trigger`: no comparte tablas ni topes. Solo
//! despacha workflows en estado `active`, y solo con la app abierta.
//!
//! El reloj lo pone el host: [`Scheduler::tick`] recibe «ahora» en segundos
//! Unix y el host lo llama cada [`TICK_SECS`]. Un salto grande entre llamadas
//! (equipo suspendido) se trata como vuelta de suspensión y aplica `catchup`.
//! Un tick sin nada vencido no toca la base: solo `list()` de workflows.
//!
//! Un sondeo **mide** sin dejar historial; el run aparece recién cuando hay un
//! cambio. El cursor nuevo del sondeo se confirma solo si ese run terminó bien,
//! así que un fallo vuelve a detectarse en la medición siguiente.

mod detect;
mod timing;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, LockResult, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;

use super::{
    Engine, EngineError, RunRecord, RunState, RunStore, default_inputs, exec, now_secs, util,
};
use crate::{
    StoreError, WorkflowRecord, WorkflowStatus, WorkflowSummary, cron::CronSchedule,
    engine::scheduler::detect::Detection, model::TriggerDef, split_kind, validate::validate,
};
use timing::{Catchup, cron_due, interval_due};

pub use detect::{Pending, PollState};

/// Segundos mínimos entre disparos de un cron, intervalo o sondeo.
pub const MIN_TRIGGER_SECS: u64 = 60;
/// Cada cuántos segundos el host llama a [`Scheduler::tick`].
pub const TICK_SECS: u64 = 30;

/// Fin de la ventana de reintento en segundos Unix: una hora desde `at` como máximo,
/// y antes si `next` marca el siguiente vencimiento.
pub fn schedule_deadline(at: u64, next: Option<u64>) -> u64 {
    let hour = at.saturating_add(3600);
    next.map_or(hour, |next| next.min(hour))
}

/// Topes e interruptor del planificador. Separados de los de `agent_trigger`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SchedulerConfig {
    /// «Pausar todos los workflows»: no se admiten disparos automáticos.
    pub paused: bool,
    /// Disparos automáticos por hora, todos los workflows juntos.
    #[ts(type = "number")]
    pub runs_per_hour: u32,
    /// Runs automáticos a la vez.
    #[ts(type = "number")]
    pub simultaneous: u32,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            paused: false,
            runs_per_hour: 60,
            simultaneous: 4,
        }
    }
}

impl SchedulerConfig {
    /// Rangos admitidos para los dos topes.
    pub const RUNS_PER_HOUR: (u32, u32) = (1, 1000);
    pub const SIMULTANEOUS: (u32, u32) = (1, 32);

    /// Deja los topes dentro de sus rangos (un valor de otra app o de una
    /// versión anterior no debe impedir arrancar).
    pub fn normalized(self) -> Self {
        Self {
            runs_per_hour: self
                .runs_per_hour
                .clamp(Self::RUNS_PER_HOUR.0, Self::RUNS_PER_HOUR.1),
            simultaneous: self
                .simultaneous
                .clamp(Self::SIMULTANEOUS.0, Self::SIMULTANEOUS.1),
            paused: self.paused,
        }
    }
}

/// Cursor de un disparador con tiempo. Se guarda por workflow, disparador y
/// versión: al cambiar la definición se empieza de cero.
#[derive(Clone, Debug, PartialEq)]
pub struct TriggerState {
    /// Versión del workflow para la que se calculó.
    pub version: u32,
    /// Próxima fecha de cron, intervalo o medición, en segundos Unix.
    pub next_fire_at: Option<u64>,
    /// Última medición de un sondeo que pudo evaluarse.
    pub last_measurement_at: Option<u64>,
    /// Mediciones desde que se activó.
    pub measurements: u64,
    /// Último fallo de la sonda, si el último intento no pudo medir.
    pub last_error: Option<String>,
    pub poll: PollState,
    pub pending_at: Option<u64>,
    pub pending_until: Option<u64>,
    pub pending_reason: Option<String>,
    pub last_skip_at: Option<u64>,
    pub last_skip_reason: Option<String>,
}

impl TriggerState {
    fn fresh(version: u32) -> Self {
        Self {
            version,
            next_fire_at: None,
            last_measurement_at: None,
            measurements: 0,
            last_error: None,
            poll: PollState::default(),
            pending_at: None,
            pending_until: None,
            pending_reason: None,
            last_skip_at: None,
            last_skip_reason: None,
        }
    }

    /// Limpia el pendiente sin borrar el último vencimiento omitido.
    fn clear_pending(&mut self) {
        self.pending_at = None;
        self.pending_until = None;
        self.pending_reason = None;
    }
}

/// Persistencia del planificador.
#[async_trait]
pub trait SchedulerStore: Send + Sync {
    /// El cursor guardado, si hay alguno.
    async fn load_trigger(
        &self,
        workflow: &str,
        trigger: &str,
    ) -> Result<Option<TriggerState>, StoreError>;
    /// Reemplaza el cursor de un disparador.
    async fn save_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        state: &TriggerState,
    ) -> Result<(), StoreError>;
    /// Registra `run` y consume el pendiente `at` del `trigger` en una transacción.
    /// `runs` es el almacén de historial (lo usa el adaptador de memoria);
    /// `false` si el pendiente ya se atendió o dejó de corresponder.
    async fn admit_trigger(
        &self,
        runs: &dyn RunStore,
        run: &RunRecord,
        trigger: &str,
        at: u64,
    ) -> Result<bool, StoreError>;
    /// Registra `reason` para el pendiente `at` (Unix) de esta `version`; si `expired`,
    /// lo convierte en omisión definitiva. `false` si cambió el pendiente.
    async fn block_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        version: u32,
        at: u64,
        reason: &str,
        expired: bool,
    ) -> Result<bool, StoreError>;
    /// Reinicia los cursores al activar un workflow, conservando la última omisión visible.
    async fn reset_triggers(&self, workflow: &str) -> Result<(), StoreError>;
    /// Todos los cursores guardados, para mostrarlos.
    async fn triggers(&self) -> Result<Vec<(String, String, TriggerState)>, StoreError>;
    /// Topes e interruptor guardados, o los predeterminados.
    async fn config(&self) -> Result<SchedulerConfig, StoreError>;
    async fn save_config(&self, config: &SchedulerConfig) -> Result<(), StoreError>;
}

/// Cursor de un disparador tal como lo muestra la interfaz, con la hora Unix y motivo de su última omisión.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct WorkflowTriggerView {
    pub workflow_id: String,
    pub trigger_id: String,
    /// `trigger.schedule`, `trigger.interval` o `trigger.poll`.
    pub kind: String,
    #[ts(type = "number | null")]
    pub next_fire_at: Option<u64>,
    #[ts(type = "number | null")]
    pub last_measurement_at: Option<u64>,
    #[ts(type = "number")]
    pub measurements: u64,
    /// Desde cuándo el candidato de un sondeo con `for` se viene sosteniendo.
    #[ts(type = "number | null")]
    pub pending_since: Option<u64>,
    pub last_error: Option<String>,
    #[ts(type = "number | null")]
    pub last_skip_at: Option<u64>,
    pub last_skip_reason: Option<String>,
}

/// Qué disparadores con tiempo hay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timed {
    Schedule,
    Interval,
    Poll,
}

impl Timed {
    fn of(kind: &str) -> Option<Self> {
        match split_kind(kind).map(|(name, _)| name) {
            Some("trigger.schedule") => Some(Self::Schedule),
            Some("trigger.interval") => Some(Self::Interval),
            Some("trigger.poll") => Some(Self::Poll),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Interval => "interval",
            Self::Poll => "poll",
        }
    }
}

/// Qué pasó con un disparo pedido desde afuera (webhook o carpeta vigilada).
/// El host lo traduce a su respuesta.
#[derive(Clone, Debug, PartialEq)]
pub enum FireOutcome {
    /// El run se lanzó.
    Fired,
    /// No existe el workflow o el disparador, o no es de ese tipo.
    NotFound,
    /// El disparo ya no corresponde o la app se está cerrando.
    Skipped,
    /// Un tope o la concurrencia del workflow impide admitir el disparo por ahora.
    AtCapacity,
    /// El planificador está en pausa general; el vigilante puede retener el evento.
    Paused,
    /// El cuerpo no cumple las entradas declaradas del workflow.
    Invalid(String),
}

/// Un disparador `trigger.file_watch` activo, tal como lo lee el watcher del
/// host para sondear la carpeta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchSpec {
    pub workflow_id: String,
    pub workflow_name: String,
    pub trigger_id: String,
    pub version: u32,
    /// Cambia al editar o volver a activar, incluso si la versión sigue siendo la misma.
    pub epoch: u64,
    pub path: String,
    /// Filtro sobre la ruta relativa; `None` = todo.
    pub glob: Option<String>,
    /// `created`, `modified`, `deleted`.
    pub events: Vec<String>,
    pub debounce_secs: u64,
}

/// El planificador. Clonar comparte cursores en memoria, reservas y topes.
#[derive(Clone)]
pub struct Scheduler {
    engine: Engine,
    store: Arc<dyn SchedulerStore>,
    control: Arc<Control>,
    /// Reloj, en segundos Unix. El de producción es el del sistema.
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    missed: Option<Arc<MissedFn>>,
    watch_changes: tokio::sync::watch::Sender<()>,
}

type MissedFn = dyn Fn(&str, u64, &str) + Send + Sync;

#[derive(Default)]
struct Control {
    config: Mutex<SchedulerConfig>,
    last_tick: AtomicU64,
    recovery_at: AtomicU64,
    /// Segundos Unix de los disparos automáticos de la última hora.
    recent: Mutex<VecDeque<u64>>,
    /// Disparador (workflow, trigger) que se está atendiendo.
    busy: Mutex<HashSet<(String, String)>>,
    /// Runs automáticos en marcha.
    active: AtomicUsize,
    /// Primer vencimiento conocido por workflow; `u64::MAX` = sin disparadores.
    agenda: Mutex<HashMap<String, u64>>,
    /// Validación por workflow y versión, para no repetirla en cada tick.
    validated: Mutex<HashMap<String, (u32, bool)>>,
    watch_epochs: Mutex<HashMap<String, u64>>,
}

/// Saca el lugar reservado de un disparador al terminar, aunque la tarea se
/// cancele.
struct Busy {
    control: Arc<Control>,
    key: (String, String),
}

impl Drop for Busy {
    fn drop(&mut self) {
        unlocked(self.control.busy.lock()).remove(&self.key);
    }
}

/// Un lugar entre los runs automáticos simultáneos.
struct Permit(Arc<Control>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

fn unlocked<'a, T>(
    result: LockResult<std::sync::MutexGuard<'a, T>>,
) -> std::sync::MutexGuard<'a, T> {
    // Un lock envenenado por un pánico ajeno no invalida estos contadores:
    // siempre son valores completos que se reemplazan enteros.
    result.unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Valida un cuerpo contra el JSON Schema de `inputs` de un workflow.
///
/// # Errores
/// Texto para mostrar: el esquema no se puede compilar o el cuerpo no cumple.
fn validate_body(schema: &Value, body: &Value) -> Result<(), String> {
    let validator = jsonschema::validator_for(schema)
        .map_err(|_| "las entradas del workflow no son un esquema válido".to_owned())?;
    let errors: Vec<String> = validator
        .iter_errors(body)
        .map(|error| error.to_string())
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "el cuerpo no cumple las entradas del workflow: {}",
            errors.join("; ")
        ))
    }
}

impl Scheduler {
    /// `config` es el punto de partida en memoria; el host suele pasar el que
    /// devolvió [`SchedulerStore::config`]. El reloj es el del sistema.
    pub fn new(engine: Engine, store: Arc<dyn SchedulerStore>, config: SchedulerConfig) -> Self {
        Self::with_clock(engine, store, config, Arc::new(now_secs))
    }

    /// Como [`Scheduler::new`], con el reloj puesto por el llamador. Sirve
    /// para las pruebas y para un host que ya tenga su propia noción del tiempo.
    pub fn with_clock(
        engine: Engine,
        store: Arc<dyn SchedulerStore>,
        config: SchedulerConfig,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            engine,
            store,
            control: Arc::new(Control {
                config: Mutex::new(config.normalized()),
                ..Control::default()
            }),
            clock,
            missed: None,
            watch_changes: tokio::sync::watch::channel(()).0,
        }
    }

    /// Conecta el aviso del host: nombre del workflow y disparador, vencimiento Unix y motivo.
    pub fn on_schedule_missed(
        mut self,
        notify: impl Fn(&str, u64, &str) + Send + Sync + 'static,
    ) -> Self {
        self.missed = Some(Arc::new(notify));
        self
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    pub fn config(&self) -> SchedulerConfig {
        *unlocked(self.control.config.lock())
    }

    pub fn paused(&self) -> bool {
        unlocked(self.control.config.lock()).paused
    }

    /// «Pausar todos los workflows». Los runs en marcha terminan; no se
    /// admite ningún disparo automático hasta que se apague.
    pub async fn set_paused(&self, paused: bool) -> Result<(), StoreError> {
        self.configure(SchedulerConfig {
            paused,
            ..self.config()
        })
        .await
    }

    /// Cambia topes e interruptor y los guarda. Los valores fuera de rango se
    /// ajustan; los runs ya en marcha no se cortan.
    pub async fn configure(&self, config: SchedulerConfig) -> Result<(), StoreError> {
        let config = config.normalized();
        self.store.save_config(&config).await?;
        *unlocked(self.control.config.lock()) = config;
        Ok(())
    }

    /// Cambia el estado de un workflow como lo haría el almacén, y además
    /// reinicia sus cursores al pasar a `active`: con `prime_on_enable`, la
    /// primera medición después de activar solo guarda el valor. El shell y
    /// las acciones del agente pasan por acá para que eso siempre se cumpla.
    pub async fn set_status(
        &self,
        id: &str,
        to: WorkflowStatus,
        now: u64,
    ) -> Result<WorkflowSummary, StoreError> {
        let summary = self.engine.inner.workflows.set_status(id, to, now).await?;
        self.forget(id);
        self.invalidate_watchers(id);
        if to == WorkflowStatus::Active {
            self.store.reset_triggers(id).await?;
        }
        Ok(summary)
    }

    /// Invalida la configuración de carpeta de `id` tras guardar, borrar o cambiar su estado.
    /// Despierta al vigilante aunque antes no hubiera carpetas activas.
    pub fn invalidate_watchers(&self, id: &str) {
        unlocked(self.control.validated.lock()).remove(id);
        let mut epochs = unlocked(self.control.watch_epochs.lock());
        let epoch = epochs.entry(id.to_owned()).or_default();
        *epoch = epoch.saturating_add(1);
        self.watch_changes.send_replace(());
    }

    /// Devuelve una suscripción para volver a leer la lista solo cuando se invalida.
    pub fn watch_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.watch_changes.subscribe()
    }

    /// Incarnación en memoria del vigilante del workflow `id`.
    fn watch_epoch(&self, id: &str) -> u64 {
        unlocked(self.control.watch_epochs.lock())
            .get(id)
            .copied()
            .unwrap_or(0)
    }

    /// Atiende lo que vence a `now` (segundos Unix). `recovering` marca una
    /// vuelta de suspensión pedida por el host; también se detecta por el salto
    /// del reloj desde el tick anterior.
    ///
    /// # Errores
    /// Los del almacén al listar workflows o guardar un cursor; un fallo de
    /// una sonda o de un run no es error de acá: queda en el cursor o en el
    /// historial.
    pub async fn tick(&self, now: u64, recovering: bool) -> Result<(), StoreError> {
        let last = self.control.last_tick.swap(now, Ordering::Relaxed);
        // Cerrando no se atiende nada: el cursor no avanza y no se pierde ningún vencimiento.
        if self.paused() || self.engine.closing() {
            return Ok(());
        }
        let recovering = recovering || last == 0 || now.saturating_sub(last) > TICK_SECS * 2;
        if recovering {
            self.control.recovery_at.store(now, Ordering::Relaxed);
        }
        let summaries = self.engine.inner.workflows.list().await?;
        let known: HashSet<String> = summaries.iter().map(|summary| summary.id.clone()).collect();
        unlocked(self.control.agenda.lock()).retain(|id, _| known.contains(id));
        for summary in summaries {
            if summary.status != WorkflowStatus::Active {
                self.forget(&summary.id);
                continue;
            }
            let due = unlocked(self.control.agenda.lock())
                .get(&summary.id)
                .copied();
            if let Some(due) = due
                && due > now
                && !recovering
            {
                continue;
            }
            self.attend(&summary.id, now, recovering).await?;
        }
        Ok(())
    }

    /// Dispara los hooks que escuchan `event`. Para los eventos de la app,
    /// `source` es `None`; para `workflow_finished` y `workflow_failed` es el id
    /// del workflow que terminó. `lineage` lleva los workflows que ya
    /// dispararon en esta cadena, y ninguno de ellos vuelve a dispararse.
    /// Devuelve cuántos hooks se lanzaron.
    pub async fn hook(
        &self,
        event: &str,
        source: Option<&str>,
        detail: &str,
        lineage: &[String],
    ) -> Result<usize, StoreError> {
        // Los runs que ya esperan el evento lo reciben aunque haya pausa: la
        // pausa frena disparos nuevos, no lo que está en marcha.
        let _ = self.engine.inner.app_events.send(super::AppEvent {
            event: event.to_owned(),
            source: source.map(str::to_owned),
            detail: detail.chars().take(1024).collect(),
        });
        if self.paused() {
            return Ok(0);
        }
        let detail: String = detail.chars().take(1024).collect();
        let mut dispatched = 0;
        for summary in self.engine.inner.workflows.list().await? {
            if summary.status != WorkflowStatus::Active
                || lineage.contains(&summary.id)
                || source == Some(summary.id.as_str())
            {
                continue;
            }
            let Some(record) = self.engine.inner.workflows.get(&summary.id).await? else {
                continue;
            };
            if record.summary.status != WorkflowStatus::Active || !self.valid(&record) {
                continue;
            }
            for trigger in &record.definition.triggers {
                let is_hook =
                    split_kind(&trigger.kind).is_some_and(|(name, _)| name == "trigger.hook");
                let listens = trigger.params["event"].as_str() == Some(event)
                    && trigger.params.get("workflow").and_then(Value::as_str) == source;
                if !is_hook || !listens {
                    continue;
                }
                let Some(permit) = self.admit() else {
                    return Ok(dispatched);
                };
                if !self.take_hour_slot(self.now()) {
                    drop(permit);
                    return Ok(dispatched);
                }
                let data = json!({
                    "kind": "hook", "event": event, "trigger_id": trigger.id, "source": source,
                    "detail": detail, "lineage": lineage,
                });
                let engine = self.engine.clone();
                let id = summary.id.clone();
                let version = record.summary.current_version;
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = engine.run_automatic(&id, version, data, None).await;
                });
                dispatched += 1;
            }
        }
        Ok(dispatched)
    }

    /// Un run real terminó: dispara los hooks `workflow_finished` o
    /// `workflow_failed` que lo escuchan. La cadena lleva el workflow que
    /// terminó, así que ni él ni sus antecesores vuelven a dispararse.
    /// Devuelve cuántos hooks se lanzaron.
    pub async fn announce(&self, run: &super::FinishedRun) -> Result<usize, StoreError> {
        let event = if run.state == RunState::Completed {
            "workflow_finished"
        } else {
            "workflow_failed"
        };
        let mut lineage = run.lineage.clone();
        lineage.push(run.workflow_id.clone());
        self.hook(event, Some(&run.workflow_id), &run.detail, &lineage)
            .await
    }

    /// Dispara un `trigger.webhook` de un workflow activo con el cuerpo ya
    /// recibido (el token lo valida el host antes de llamar). El cuerpo se
    /// valida contra los `inputs` del workflow y, si es un objeto, pasa como
    /// entradas del run; siempre queda disponible como `trigger.body`.
    ///
    /// # Errores
    /// Los del almacén al leer el workflow.
    pub async fn webhook(
        &self,
        workflow_id: &str,
        trigger_id: &str,
        body: Value,
    ) -> Result<FireOutcome, StoreError> {
        if self.paused() {
            return Ok(FireOutcome::Skipped);
        }
        let Some(record) = self.engine.inner.workflows.get(workflow_id).await? else {
            return Ok(FireOutcome::NotFound);
        };
        if record.summary.status != WorkflowStatus::Active {
            return Ok(FireOutcome::Skipped);
        }
        let listens = record.definition.triggers.iter().any(|trigger| {
            trigger.id == trigger_id
                && split_kind(&trigger.kind).map(|(name, _)| name) == Some("trigger.webhook")
        });
        if !listens || !self.valid(&record) {
            return Ok(if listens {
                FireOutcome::Skipped
            } else {
                FireOutcome::NotFound
            });
        }
        if let Err(message) = validate_body(&record.definition.inputs, &body) {
            return Ok(FireOutcome::Invalid(message));
        }
        let data = json!({"kind": "webhook", "trigger_id": trigger_id, "body": body});
        let inputs = if data["body"].is_object() {
            data["body"].clone()
        } else {
            json!({})
        };
        Ok(self.fire_run(&record, data, inputs))
    }

    /// Admite un cambio (`created`, `modified` o `deleted`) detectado en `path`
    /// para el disparador `trigger_id` de la versión activa de `workflow_id`.
    /// `Fired` significa que el motor ya registró el run.
    ///
    /// # Errores
    /// Los del almacén al leer el workflow o registrar el run: se puede reintentar.
    pub async fn file_watch(
        &self,
        workflow_id: &str,
        trigger_id: &str,
        event: &str,
        path: &str,
    ) -> Result<FireOutcome, StoreError> {
        self.fire_file_watch(workflow_id, trigger_id, event, path, None)
            .await
    }

    /// Como [`Self::file_watch`], pero también exige que siga vigente la `spec`
    /// bajo la que se observó el cambio (versión y activación).
    pub async fn file_watch_for(
        &self,
        spec: &WatchSpec,
        event: &str,
        path: &str,
    ) -> Result<FireOutcome, StoreError> {
        self.fire_file_watch(&spec.workflow_id, &spec.trigger_id, event, path, Some(spec))
            .await
    }

    /// Implementa la admisión con los topes del planificador y del motor. `observed` es
    /// la configuración que vio el vigilante, si el evento salió de una cola local.
    async fn fire_file_watch(
        &self,
        workflow_id: &str,
        trigger_id: &str,
        event: &str,
        path: &str,
        observed: Option<&WatchSpec>,
    ) -> Result<FireOutcome, StoreError> {
        if self.engine.closing()
            || observed.is_some_and(|spec| self.watch_epoch(workflow_id) != spec.epoch)
        {
            return Ok(FireOutcome::Skipped);
        }
        if self.paused() {
            return Ok(FireOutcome::Paused);
        }
        let Some(record) = self.engine.inner.workflows.get(workflow_id).await? else {
            return Ok(FireOutcome::NotFound);
        };
        let version = record.summary.current_version;
        if record.summary.status != WorkflowStatus::Active
            || observed.is_some_and(|spec| spec.version != version)
            || !self.valid(&record)
        {
            return Ok(FireOutcome::Skipped);
        }
        let listens = record.definition.triggers.iter().any(|trigger| {
            trigger.id == trigger_id
                && split_kind(&trigger.kind).map(|(name, _)| name) == Some("trigger.file_watch")
        });
        if !listens {
            return Ok(FireOutcome::NotFound);
        }
        let Some(permit) = self.admit() else {
            return Ok(FireOutcome::AtCapacity);
        };
        let now = self.now();
        if !self.take_hour_slot(now) {
            return Ok(FireOutcome::AtCapacity);
        }
        let data = json!({
            "kind": "file_watch", "trigger_id": trigger_id,
            "event": event, "path": path,
        });
        match self
            .engine
            .start_file_watch(workflow_id, version, data)
            .await
        {
            Ok(done) => {
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = done.await;
                });
                Ok(FireOutcome::Fired)
            }
            Err(error) => {
                self.refund_hour_slot(now);
                match error {
                    EngineError::Deferred => Ok(FireOutcome::AtCapacity),
                    EngineError::NotFound => Ok(FireOutcome::NotFound),
                    EngineError::NotApproved | EngineError::Closing => Ok(FireOutcome::Skipped),
                    EngineError::Store(error) => Err(error),
                    _ => Ok(FireOutcome::Invalid(error.to_string())),
                }
            }
        }
    }

    /// Deja `message` en el historial de la `spec` vigente, con el total `discarded` sin rutas.
    /// Devuelve `false` si el workflow cambió o dejó de estar activo; un error permite reintentar.
    pub async fn note_file_watch(
        &self,
        spec: &WatchSpec,
        message: &str,
        discarded: u64,
    ) -> Result<bool, StoreError> {
        if self.engine.closing() || self.watch_epoch(&spec.workflow_id) != spec.epoch {
            return Ok(false);
        }
        let data =
            json!({"kind": "file_watch", "trigger_id": spec.trigger_id, "discarded": discarded});
        let detail = format!("{} · {message}", spec.trigger_id);
        match self
            .engine
            .note_file_watch(&spec.workflow_id, spec.version, data, &detail)
            .await
        {
            Ok(()) => Ok(true),
            Err(EngineError::NotApproved | EngineError::NotFound) => Ok(false),
            Err(EngineError::Store(error)) => Err(error),
            Err(error) => Err(StoreError::Storage(error.to_string())),
        }
    }

    /// Los `trigger.file_watch` de los workflows activos, para que el watcher
    /// del host sepa qué carpetas sondear.
    ///
    /// # Errores
    /// Los del almacén al listar o leer workflows.
    pub async fn watch_triggers(&self) -> Result<Vec<WatchSpec>, StoreError> {
        let mut specs = Vec::new();
        for summary in self.engine.inner.workflows.list().await? {
            if summary.status != WorkflowStatus::Active {
                continue;
            }
            let epoch = self.watch_epoch(&summary.id);
            let Some(record) = self.engine.inner.workflows.get(&summary.id).await? else {
                continue;
            };
            if record.summary.status != WorkflowStatus::Active || !self.valid(&record) {
                continue;
            }
            for trigger in &record.definition.triggers {
                if split_kind(&trigger.kind).map(|(name, _)| name) != Some("trigger.file_watch") {
                    continue;
                }
                let Some(path) = trigger.params["path"].as_str() else {
                    continue;
                };
                let glob = trigger.params["glob"].as_str().map(str::to_owned);
                let mut events: Vec<String> = trigger.params["events"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|event| matches!(*event, "created" | "modified" | "deleted"))
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if events.is_empty() {
                    events = vec![
                        "created".to_owned(),
                        "modified".to_owned(),
                        "deleted".to_owned(),
                    ];
                }
                specs.push(WatchSpec {
                    workflow_id: summary.id.clone(),
                    workflow_name: record.summary.name.clone(),
                    trigger_id: trigger.id.clone(),
                    version: record.summary.current_version,
                    epoch,
                    path: path.to_owned(),
                    glob,
                    events,
                    debounce_secs: trigger.params["debounce_secs"]
                        .as_u64()
                        .unwrap_or(2)
                        .min(60),
                });
            }
        }
        Ok(specs)
    }

    /// Lanza el run de un webhook respetando los topes comunes.
    fn fire_run(&self, record: &WorkflowRecord, data: Value, inputs: Value) -> FireOutcome {
        let Some(permit) = self.admit() else {
            return FireOutcome::AtCapacity;
        };
        if !self.take_hour_slot(self.now()) {
            return FireOutcome::AtCapacity;
        }
        let engine = self.engine.clone();
        let id = record.summary.id.clone();
        let version = record.summary.current_version;
        tokio::spawn(async move {
            let _permit = permit;
            let _ = engine
                .run_automatic_with_inputs(&id, version, data, inputs)
                .await;
        });
        FireOutcome::Fired
    }

    /// ¿No hay ningún disparo automático en atención ni run automático en
    /// marcha? El host lo consulta antes de cerrar, para no cortar un run.
    pub fn idle(&self) -> bool {
        unlocked(self.control.busy.lock()).is_empty()
            && self.control.active.load(Ordering::Relaxed) <= self.engine.parked()
    }

    /// Topes, próximas fechas activas y últimas omisiones de los disparadores con tiempo.
    pub async fn view(&self) -> Result<(SchedulerConfig, Vec<WorkflowTriggerView>), StoreError> {
        let mut triggers = Vec::new();
        for summary in self.engine.inner.workflows.list().await? {
            let active = summary.status == WorkflowStatus::Active;
            let Some(record) = self.engine.inner.workflows.get(&summary.id).await? else {
                continue;
            };
            for trigger in &record.definition.triggers {
                let Some(kind) = Timed::of(&trigger.kind) else {
                    continue;
                };
                let state = self
                    .store
                    .load_trigger(&summary.id, &trigger.id)
                    .await?
                    .filter(|state| state.version == record.summary.current_version)
                    .unwrap_or_else(|| TriggerState::fresh(record.summary.current_version));
                if !active && state.last_skip_at.is_none() {
                    continue;
                }
                triggers.push(WorkflowTriggerView {
                    workflow_id: summary.id.clone(),
                    trigger_id: trigger.id.clone(),
                    kind: kind.name().to_owned(),
                    next_fire_at: if active { state.next_fire_at } else { None },
                    last_measurement_at: state.last_measurement_at,
                    measurements: state.measurements,
                    pending_since: state.poll.pending.as_ref().map(|pending| pending.since),
                    last_error: state.last_error,
                    last_skip_at: state.last_skip_at,
                    last_skip_reason: state.last_skip_reason,
                });
            }
        }
        Ok((self.config(), triggers))
    }

    /// Revisa los disparadores con tiempo de un workflow activo.
    async fn attend(
        &self,
        workflow_id: &str,
        now: u64,
        recovering: bool,
    ) -> Result<(), StoreError> {
        let Some(record) = self.engine.inner.workflows.get(workflow_id).await? else {
            self.forget(workflow_id);
            return Ok(());
        };
        if record.summary.status != WorkflowStatus::Active || !self.valid(&record) {
            self.forget(workflow_id);
            return Ok(());
        }
        let definition = Arc::new(record.definition);
        let version = record.summary.current_version;
        let mut earliest = u64::MAX;
        for trigger in &definition.triggers {
            let Some(kind) = Timed::of(&trigger.kind) else {
                continue;
            };
            let Some(busy) = self.reserve(workflow_id, &trigger.id) else {
                // Lo está atendiendo otro tick: se vuelve a mirar en el próximo.
                earliest = earliest.min(now);
                continue;
            };
            let mut state = self
                .store
                .load_trigger(workflow_id, &trigger.id)
                .await?
                .filter(|state| state.version == version)
                .unwrap_or_else(|| TriggerState::fresh(version));
            let recovering = recovering
                || state
                    .next_fire_at
                    .is_some_and(|at| at < self.control.recovery_at.load(Ordering::Relaxed));
            let due = if state.pending_at.is_some() {
                timing::Due {
                    fire: Vec::new(),
                    next: state.next_fire_at,
                }
            } else {
                match kind {
                    Timed::Schedule => {
                        let Some(cron) = cron_of(trigger) else {
                            drop(busy);
                            continue;
                        };
                        let catchup: Catchup = serde_json::from_value(
                            trigger
                                .params
                                .get("catchup")
                                .cloned()
                                .unwrap_or(json!("once")),
                        )
                        .unwrap_or_default();
                        cron_due(state.next_fire_at, now, recovering, catchup, |after| {
                            cron.next_after(after)
                        })
                    }
                    Timed::Interval | Timed::Poll => {
                        let Some(every) = every_of(trigger) else {
                            drop(busy);
                            continue;
                        };
                        interval_due(state.next_fire_at, now, every, kind == Timed::Poll)
                    }
                }
            };
            if kind != Timed::Poll && (state.pending_at.is_some() || !due.fire.is_empty()) {
                earliest = earliest.min(now);
                let mut dates = due.fire.into_iter().map(|at| {
                    let base = if recovering { now } else { at };
                    let next = match kind {
                        Timed::Schedule if !recovering => {
                            cron_of(trigger).and_then(|cron| cron.next_after(at))
                        }
                        Timed::Interval if !recovering => {
                            every_of(trigger).and_then(|every| at.checked_add(every))
                        }
                        _ => due.next,
                    };
                    (at, schedule_deadline(base, next))
                });
                if state.pending_at.is_none()
                    && let Some((at, until)) = dates.next()
                {
                    state.pending_at = Some(at);
                    state.pending_until = Some(until);
                    state.next_fire_at = due.next;
                    self.store
                        .save_trigger(workflow_id, &trigger.id, &state)
                        .await?;
                }
                let remaining: Vec<_> = dates.collect();
                let scheduler = self.clone();
                let trigger = trigger.clone();
                let definition = Arc::clone(&definition);
                tokio::spawn(async move {
                    let _busy = busy;
                    scheduler
                        .dispatch(&definition, &trigger, kind, state, remaining, now)
                        .await;
                });
                continue;
            }
            earliest = earliest.min(due.next.unwrap_or(now));
            if due.fire.is_empty() {
                if state.next_fire_at != due.next {
                    let next = due.next;
                    self.store
                        .save_trigger(
                            workflow_id,
                            &trigger.id,
                            &TriggerState {
                                next_fire_at: next,
                                ..state
                            },
                        )
                        .await?;
                }
                drop(busy);
                continue;
            }
            let Some(permit) = self.admit() else {
                drop(busy);
                continue;
            };
            let scheduler = self.clone();
            let trigger = trigger.clone();
            let definition = Arc::clone(&definition);
            let workflow_id = workflow_id.to_owned();
            let state = TriggerState {
                next_fire_at: due.next,
                ..state
            };
            tokio::spawn(async move {
                let _busy = busy;
                let _permit = permit;
                if scheduler
                    .store
                    .save_trigger(&workflow_id, &trigger.id, &state)
                    .await
                    .is_ok()
                {
                    scheduler.measure(&definition, &trigger, state, now).await;
                }
            });
        }
        unlocked(self.control.agenda.lock()).insert(workflow_id.to_owned(), earliest);
        Ok(())
    }

    /// Atiende el pendiente persistido y, para `catchup: all`, las demás fechas de este tick
    /// mientras se puedan admitir. Conserva un solo pendiente si se agota el cupo.
    async fn dispatch(
        &self,
        definition: &crate::Workflow,
        trigger: &TriggerDef,
        kind: Timed,
        mut state: TriggerState,
        remaining: Vec<(u64, u64)>,
        observed_at: u64,
    ) {
        let Some(first) = state.pending_at else {
            return;
        };
        let workflow_id = &definition.id;
        let name = format!("{} · {}", definition.name, trigger.id);
        let first_until = state
            .pending_until
            .unwrap_or_else(|| schedule_deadline(first, None));
        for (at, until) in std::iter::once((first, first_until)).chain(remaining) {
            if self.paused() || self.engine.closing() {
                return;
            }
            if state.pending_at != Some(at) {
                state.pending_at = Some(at);
                state.pending_until = Some(until);
                if self
                    .store
                    .save_trigger(workflow_id, &trigger.id, &state)
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let now = self.now().max(observed_at);
            if now >= until {
                let reason = state
                    .pending_reason
                    .take()
                    .unwrap_or_else(|| "deadline".into());
                if matches!(
                    self.store
                        .block_trigger(workflow_id, &trigger.id, state.version, at, &reason, true)
                        .await,
                    Ok(true)
                ) && let Some(notify) = &self.missed
                {
                    notify(&name, at, &reason);
                }
                return;
            }
            let reason = self
                .admit_timed(workflow_id, trigger, kind, state.version, at, now)
                .await;
            if let Err(reason) = reason {
                if let Some(reason) = reason
                    && state.pending_reason.as_deref() != Some(reason)
                {
                    let _ = self
                        .store
                        .block_trigger(workflow_id, &trigger.id, state.version, at, reason, false)
                        .await;
                }
                return;
            }
            state.clear_pending();
            if kind == Timed::Interval {
                // Se cuenta desde la finalización. Ante un corte queda el cursor que ya se guardó.
                state.next_fire_at = every_of(trigger)
                    .and_then(|every| self.now().max(observed_at).checked_add(every));
                let _ = self
                    .store
                    .save_trigger(workflow_id, &trigger.id, &state)
                    .await;
            }
        }
    }

    /// Reserva cupo a `now` y admite `at` (segundos Unix), esperando al run ya admitido.
    /// `Err(Some(motivo))` conserva el pendiente; `Err(None)` si quedó obsoleto o está cerrando.
    async fn admit_timed(
        &self,
        workflow_id: &str,
        trigger: &TriggerDef,
        kind: Timed,
        version: u32,
        at: u64,
        now: u64,
    ) -> Result<(), Option<&'static str>> {
        let _permit = self.admit().ok_or(Some("busy"))?;
        if !self.take_hour_slot(now) {
            return Err(Some("hour_limit"));
        }
        let data = json!({"kind":kind.name(), "trigger_id":trigger.id, "scheduled_at":at});
        match self
            .engine
            .start_scheduled(
                workflow_id,
                version,
                data,
                self.store.as_ref(),
                &trigger.id,
                at,
            )
            .await
        {
            Ok(done) => {
                let _ = done.await;
                Ok(())
            }
            Err(error) => {
                self.refund_hour_slot(now);
                Err(match error {
                    EngineError::Deferred => Some("workflow_limit"),
                    EngineError::NotApproved | EngineError::NotFound | EngineError::Closing => None,
                    _ => Some("storage"),
                })
            }
        }
    }

    /// Mide la sonda y, si hay cambio, corre el workflow con lo medido.
    async fn measure(
        &self,
        definition: &crate::Workflow,
        trigger: &TriggerDef,
        mut state: TriggerState,
        now: u64,
    ) {
        let failed = |state: &mut TriggerState, error: String| {
            state.last_error = Some(error.chars().take(500).collect());
        };
        let inputs = default_inputs(definition);
        let seed = match exec::probe(
            &self.engine.inner,
            definition,
            trigger.params["probe"].as_str().unwrap_or_default(),
            inputs,
        )
        .await
        {
            Ok(seed) => seed,
            Err(error) => {
                failed(&mut state, error);
                let _ = self
                    .store
                    .save_trigger(&definition.id, &trigger.id, &state)
                    .await;
                return;
            }
        };
        let rule = match serde_json::from_value::<Detection>(trigger.params["detect"].clone()) {
            Ok(rule) => rule,
            Err(error) => {
                failed(&mut state, format!("regla de detección inválida: {error}"));
                let _ = self
                    .store
                    .save_trigger(&definition.id, &trigger.id, &state)
                    .await;
                return;
            }
        };
        let inner = &self.engine.inner;
        let value = match inner.expr.eval(&rule.key, &seed.scope) {
            Ok(value) => value,
            Err(error) => {
                failed(&mut state, format!("`detect.key`: {error}"));
                let _ = self
                    .store
                    .save_trigger(&definition.id, &trigger.id, &state)
                    .await;
                return;
            }
        };
        let observation =
            match rule.observe(state.poll.clone(), value, now, &inner.expr, &seed.scope) {
                Ok(observation) => observation,
                Err(error) => {
                    failed(&mut state, error);
                    let _ = self
                        .store
                        .save_trigger(&definition.id, &trigger.id, &state)
                        .await;
                    return;
                }
            };
        state.poll = observation.state;
        state.last_measurement_at = Some(now);
        state.measurements = state.measurements.saturating_add(1);
        state.last_error = None;
        if self
            .store
            .save_trigger(&definition.id, &trigger.id, &state)
            .await
            .is_err()
        {
            return;
        }
        let Some(fire) = observation.fire else {
            return;
        };
        if !self.take_hour_slot(self.now()) {
            return;
        }
        let data = json!({
            "kind": "poll", "trigger_id": trigger.id,
            "previous": fire.previous, "value": fire.value, "probe": seed.outputs(),
        });
        let version = state.version;
        let finished = self
            .engine
            .run_automatic(&definition.id, version, data, Some(seed))
            .await;
        // Solo un run exitoso confirma el cambio; si falló, vuelve a detectarse.
        if finished.is_ok_and(|run| run.state == RunState::Completed) {
            state.poll = fire.committed;
            let _ = self
                .store
                .save_trigger(&definition.id, &trigger.id, &state)
                .await;
        }
    }

    /// Reserva un disparador para que dos ticks no lo atiendan a la vez.
    fn reserve(&self, workflow: &str, trigger: &str) -> Option<Busy> {
        let key = (workflow.to_owned(), trigger.to_owned());
        unlocked(self.control.busy.lock())
            .insert(key.clone())
            .then(|| Busy {
                control: Arc::clone(&self.control),
                key,
            })
    }

    /// Un lugar entre los runs automáticos simultáneos, si queda alguno.
    fn admit(&self) -> Option<Permit> {
        let limit = self.config().simultaneous as usize;
        self.control
            .active
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |active| {
                // Lo que espera a la persona no ocupa cupo.
                (active.saturating_sub(self.engine.parked()) < limit).then_some(active + 1)
            })
            .ok()?;
        Some(Permit(Arc::clone(&self.control)))
    }

    /// Anota un disparo automático en la última hora; `false` si el tope está
    /// lleno y hay que esperar.
    fn take_hour_slot(&self, now: u64) -> bool {
        let limit = self.config().runs_per_hour as usize;
        let mut recent = unlocked(self.control.recent.lock());
        while recent
            .front()
            .is_some_and(|at| now.saturating_sub(*at) >= 3600)
        {
            recent.pop_front();
        }
        if recent.len() >= limit {
            return false;
        }
        recent.push_back(now);
        true
    }

    /// Devuelve el cupo tomado a `at` (segundos Unix) cuando el motor no admitió el run.
    fn refund_hour_slot(&self, at: u64) {
        let mut recent = unlocked(self.control.recent.lock());
        if let Some(index) = recent.iter().rposition(|&slot| slot == at) {
            recent.remove(index);
        }
    }

    /// Un workflow se valida una vez por versión: uno inválido nunca se
    /// despacha (puede quedar `active` de una versión anterior del catálogo).
    fn valid(&self, record: &WorkflowRecord) -> bool {
        let version = record.summary.current_version;
        let mut cache = unlocked(self.control.validated.lock());
        if let Some((cached, valid)) = cache.get(&record.summary.id)
            && *cached == version
        {
            return *valid;
        }
        let valid = validate(&record.definition, &self.engine.inner.catalog).is_empty();
        cache.insert(record.summary.id.clone(), (version, valid));
        valid
    }

    fn forget(&self, workflow_id: &str) {
        unlocked(self.control.agenda.lock()).remove(workflow_id);
    }
}

fn cron_of(trigger: &TriggerDef) -> Option<CronSchedule> {
    trigger.params["cron"].as_str()?.parse().ok()
}

/// Período de un intervalo o sondeo, en segundos, si llega al mínimo.
fn every_of(trigger: &TriggerDef) -> Option<u64> {
    util::parse_duration(trigger.params["every"].as_str()?)
        .map(|duration| duration.as_secs())
        .filter(|seconds| *seconds >= MIN_TRIGGER_SECS)
}

/// Almacén en memoria de los cursores del planificador: para pruebas.
#[derive(Default)]
pub struct MemorySchedulerStore {
    inner: Mutex<MemoryInner>,
    writes: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct MemoryInner {
    triggers: HashMap<(String, String), TriggerState>,
    config: SchedulerConfig,
}

impl MemorySchedulerStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryInner> {
        unlocked(self.inner.lock())
    }
}

#[async_trait]
impl SchedulerStore for MemorySchedulerStore {
    async fn load_trigger(
        &self,
        workflow: &str,
        trigger: &str,
    ) -> Result<Option<TriggerState>, StoreError> {
        Ok(self
            .lock()
            .triggers
            .get(&(workflow.to_owned(), trigger.to_owned()))
            .cloned())
    }

    async fn save_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        state: &TriggerState,
    ) -> Result<(), StoreError> {
        let _write = self.writes.lock().await;
        self.lock()
            .triggers
            .insert((workflow.to_owned(), trigger.to_owned()), state.clone());
        Ok(())
    }

    async fn admit_trigger(
        &self,
        runs: &dyn RunStore,
        run: &RunRecord,
        trigger: &str,
        at: u64,
    ) -> Result<bool, StoreError> {
        let _write = self.writes.lock().await;
        let key = (run.workflow_id.clone(), trigger.to_owned());
        if !self
            .lock()
            .triggers
            .get(&key)
            .is_some_and(|state| state.version == run.version && state.pending_at == Some(at))
        {
            return Ok(false);
        }
        runs.create_run(run).await?;
        if let Some(state) = self.lock().triggers.get_mut(&key) {
            state.clear_pending();
        }
        Ok(true)
    }

    async fn block_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        version: u32,
        at: u64,
        reason: &str,
        expired: bool,
    ) -> Result<bool, StoreError> {
        let _write = self.writes.lock().await;
        let mut inner = self.lock();
        let Some(state) = inner
            .triggers
            .get_mut(&(workflow.into(), trigger.into()))
            .filter(|state| state.version == version && state.pending_at == Some(at))
        else {
            return Ok(false);
        };
        if expired {
            state.last_skip_at = Some(at);
            state.last_skip_reason = Some(reason.into());
            state.clear_pending();
        } else {
            state.pending_reason = Some(reason.into());
        }
        Ok(true)
    }

    async fn reset_triggers(&self, workflow: &str) -> Result<(), StoreError> {
        let _write = self.writes.lock().await;
        self.lock().triggers.retain(|(id, _), state| {
            if id != workflow {
                return true;
            }
            if state.last_skip_at.is_none() {
                return false;
            }
            *state = TriggerState {
                last_skip_at: state.last_skip_at,
                last_skip_reason: state.last_skip_reason.take(),
                ..TriggerState::fresh(state.version)
            };
            true
        });
        Ok(())
    }

    async fn triggers(&self) -> Result<Vec<(String, String, TriggerState)>, StoreError> {
        Ok(self
            .lock()
            .triggers
            .iter()
            .map(|((workflow, trigger), state)| (workflow.clone(), trigger.clone(), state.clone()))
            .collect())
    }

    async fn config(&self) -> Result<SchedulerConfig, StoreError> {
        Ok(self.lock().config)
    }

    async fn save_config(&self, config: &SchedulerConfig) -> Result<(), StoreError> {
        self.lock().config = config.normalized();
        Ok(())
    }
}

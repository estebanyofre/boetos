//! Motor de ejecución de workflows.
//!
//! Recorre el grafo, ejecuta cada nodo con reintentos, plazos y permisos,
//! deja una traza persistida de cada paso y respeta la concurrencia que declara
//! el workflow. No sabe cómo se muestra un aviso ni a qué proveedor se le habla:
//! eso lo aporta el host por [`NodeHost`], y el registro de runs por [`RunStore`].
//!
//! Garantías que importan:
//! - **Permisos.** Antes de correr se valida el workflow completo; un nodo que
//!   necesita un permiso que el workflow no concede nunca llega a ejecutarse.
//! - **Límites duros.** Plazo por run y por nodo, tope de pasos, tope de
//!   iteraciones y presupuesto de tokens, por run y por día.
//! - **Sin repetir efectos.** Un run interrumpido se reintenta con
//!   [`StartRequest::resume_from`]: los pasos ya completados se reutilizan en
//!   vez de ejecutarse de nuevo.
//! - **Ejecución en seco.** Los nodos con efectos no hacen nada: devuelven una
//!   salida simulada (o una fijada) y dicen qué habrían hecho.

mod exec;
mod files;
pub mod host;
mod human;
mod nodes;
pub mod scheduler;
pub mod store;
pub(crate) mod util;

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::FutureExt;
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, Semaphore, broadcast, mpsc, oneshot},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

pub use host::{HttpReply, HttpRequest, LlmFailure, LlmReply, LlmRequest, McpReply, NodeHost};
pub use store::{
    MemoryRunStore, RunRecord, RunState, RunStore, StepRecord, StepState, TokenRequest, Usage,
};

use crate::{
    catalog::Catalog,
    expr::Expressions,
    model::{Concurrency, ConcurrencyMode, OnExceeded, Workflow},
    repository::{StoreError, WorkflowStatus, WorkflowStore},
    validate::validate,
};
use exec::{Abort, RunShared, TraceMode};

/// Límites globales del motor. Los workflows pueden pedir menos, nunca más.
#[derive(Clone, Debug)]
pub struct EngineLimits {
    /// Plazo máximo de un run completo.
    pub run_timeout: Duration,
    /// Plazo de un nodo simple si no declara `timeout`.
    pub node_timeout: Duration,
    /// Pasos que puede registrar un run (corta bucles anidados desbocados).
    pub max_steps: u32,
    /// Runs reales por workflow en las últimas 24 horas.
    pub max_runs_per_day: u32,
    /// Tokens por workflow en las últimas 24 horas.
    pub max_tokens_per_day: u64,
    /// Model requests in flight across all workflows (minimum one).
    pub max_parallel_llm: usize,
}

impl Default for EngineLimits {
    fn default() -> Self {
        Self {
            run_timeout: Duration::from_secs(10 * 60),
            node_timeout: Duration::from_secs(5 * 60),
            max_steps: 5_000,
            max_runs_per_day: 500,
            max_tokens_per_day: 500_000,
            max_parallel_llm: 4,
        }
    }
}

/// Aviso de que algo cambió; quien lo recibe vuelve a pedir el estado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    /// Un run cambió de estado o registró un paso.
    RunChanged { workflow_id: String, run_id: String },
}

/// Pedido de ejecución.
#[derive(Clone, Debug, Default)]
pub struct StartRequest {
    pub workflow_id: String,
    /// Valores de entrada; se validan contra `inputs` del workflow.
    pub inputs: Value,
    /// Lo que aporta el disparador (`trigger.*`). Con `null` es `{"kind":"manual"}`.
    pub trigger: Value,
    /// Sin efectos: los nodos con riesgo distinto de `read` se simulan.
    pub dry_run: bool,
    /// Salidas fijadas por nodo (`id` → salida) para las ejecuciones en seco.
    /// Un nodo fijado no se ejecuta y sigue por su primer puerto.
    pub pinned: BTreeMap<String, Value>,
    /// Reintentar este run reutilizando sus pasos completados.
    pub resume_from: Option<String>,
    /// Termina el run (con éxito) apenas corre este nodo del grafo principal:
    /// «ejecutar hasta aquí» del editor. Su salida es la del run.
    pub until: Option<String>,
    /// De quién depende: si se cancela, el run también. Por defecto, de nadie.
    pub cancel: CancellationToken,
}

/// Qué pasó con un pedido de ejecución.
#[derive(Clone, Debug, PartialEq)]
pub enum StartOutcome {
    Started {
        run_id: String,
    },
    /// Espera su turno (`concurrency.mode = queued`).
    Queued {
        run_id: String,
    },
    /// No entró. `run` es lo que quedó registrado (si el workflow pide avisos).
    Ignored {
        run: Box<RunRecord>,
    },
}

/// Fallos al pedir una ejecución. Un run que empieza y falla no es un error de
/// acá: queda como `Failed` en su registro.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("el workflow no existe")]
    NotFound,
    #[error("el run a reintentar no existe o no es de este workflow")]
    RunNotFound,
    #[error("un run en marcha no se puede reintentar")]
    RunStillLive,
    #[error("el reintento requiere la misma versión aprobada, entradas y disparador")]
    ResumeMismatch,
    #[error(
        "el paso «{0}» se interrumpió durante un efecto; revisá su resultado antes de volver a ejecutar"
    )]
    UnconfirmedEffect(String),
    #[error("el workflow sigue en borrador: aprobalo antes de ejecutarlo (o probalo en seco)")]
    NotApproved,
    #[error("el workflow no es válido: {0}")]
    Invalid(String),
    #[error("entradas inválidas: {0}")]
    InvalidInputs(String),
    #[error("la app se está cerrando")]
    Closing,
    #[error("un límite del workflow impide admitir el disparo")]
    Deferred,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Identidad del pendiente que tiene que confirmarse al registrar el run.
struct ScheduledStart<'a> {
    store: &'a dyn scheduler::SchedulerStore,
    trigger_id: &'a str,
    at: u64,
}

/// Los disparos que conserva el planificador esperan cupo sin crear runs ignorados.
enum Admission<'a> {
    Standard,
    FileWatch,
    Scheduled(ScheduledStart<'a>),
}

struct Queued {
    prepared: Prepared,
    done: Option<oneshot::Sender<RunRecord>>,
}

#[derive(Default)]
struct Slot {
    active: Vec<(String, CancellationToken)>,
    previews: Vec<(String, CancellationToken)>,
    queue: VecDeque<Queued>,
}

/// Un run listo para arrancar.
struct Prepared {
    run: RunRecord,
    def: Arc<Workflow>,
    pinned: BTreeMap<String, Value>,
    until: Option<String>,
    reuse: HashMap<String, StepRecord>,
    /// Salidas de la sonda medidas antes de disparar (solo `trigger.poll`).
    probe: Option<exec::Probe>,
    /// Pausas abiertas antes de un reinicio: camino y desde cuándo (segundos Unix).
    waiting_since: HashMap<String, u64>,
    /// Primer `seq` libre de la traza (0 en un run nuevo).
    first_seq: u32,
    /// El run ocupa un cupo simultáneo del planificador.
    holds_permit: bool,
    /// Token del que depende el run ([`StartRequest::cancel`]).
    parent: CancellationToken,
}

/// Un evento de la app (los que escucha `trigger.hook`).
#[derive(Clone, Debug)]
pub(crate) struct AppEvent {
    pub event: String,
    pub source: Option<String>,
    pub detail: String,
}

/// Aviso de que un run real terminó, para encadenar workflows.
#[derive(Clone, Debug, PartialEq)]
pub struct FinishedRun {
    pub workflow_id: String,
    pub run_id: String,
    /// `completed` o `failed`.
    pub state: RunState,
    /// Mensaje de error o salida del run, recortada.
    pub detail: String,
    /// Workflows que ya dispararon a este, según su disparador.
    pub lineage: Vec<String>,
}

pub(crate) struct Inner {
    pub(crate) workflows: Arc<dyn WorkflowStore>,
    pub(crate) runs: Arc<dyn RunStore>,
    pub(crate) host: Arc<dyn NodeHost>,
    pub(crate) catalog: Catalog,
    pub(crate) limits: EngineLimits,
    pub(crate) expr: Expressions,
    slots: Mutex<HashMap<String, Slot>>,
    llm_slots: Arc<Semaphore>,
    /// Serializa leer y escribir el estado en `flow.throttle` y `data.dedupe`.
    pub(crate) state_gate: Mutex<()>,
    /// Eventos de la app, para los nodos `flow.wait_for_event` en espera.
    pub(crate) app_events: broadcast::Sender<AppEvent>,
    /// Pausas abiertas, por (run, camino del paso).
    pub(crate) pending: std::sync::Mutex<HashMap<(String, String), human::Pending>>,
    /// Runs automáticos detenidos en una pausa: no ocupan cupo simultáneo.
    pub(crate) parked: Arc<AtomicUsize>,
    /// La app se está cerrando: no entra nada nuevo y lo cortado queda `interrupted`.
    closing: AtomicBool,
    events: broadcast::Sender<EngineEvent>,
    /// Runs reales que terminaron. Es una cola sin pérdida: los avisos de
    /// `events` se pueden saltear, y encadenar workflows no puede perderse.
    finished: mpsc::UnboundedSender<FinishedRun>,
    /// El único receptor de `finished`, hasta que el host lo retire.
    finished_rx: std::sync::Mutex<Option<mpsc::UnboundedReceiver<FinishedRun>>>,
}

/// Detalle breve de un run terminado: el error, o la salida como texto.
fn detail_of(run: &RunRecord) -> String {
    let text = run.error.clone().unwrap_or_else(|| match &run.output {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    });
    text.chars().take(2048).collect()
}

/// Workflows que dispararon a este run, según su disparador.
fn lineage_of(trigger: &Value) -> Vec<String> {
    trigger
        .get("lineage")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

impl Inner {
    pub(crate) fn emit(&self, workflow_id: &str, run_id: &str) {
        let _ = self.events.send(EngineEvent::RunChanged {
            workflow_id: workflow_id.to_owned(),
            run_id: run_id.to_owned(),
        });
    }

    /// Avisa de un run real terminado. Las pruebas en seco y los runs
    /// ignorados no encadenan nada.
    fn announce(&self, run: &RunRecord) {
        if !run.dry_run && matches!(run.state, RunState::Completed | RunState::Failed) {
            let _ = self.finished.send(FinishedRun {
                workflow_id: run.workflow_id.clone(),
                run_id: run.id.clone(),
                state: run.state,
                detail: detail_of(run),
                lineage: lineage_of(&run.trigger),
            });
        }
    }
}

/// El motor. Es barato de clonar: comparte todo por dentro.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

/// Segundos Unix actuales.
pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Las entradas de un workflow que se dispara solo: los `default` de su
/// esquema. Un disparador automático no recibe valores de nadie.
pub(crate) fn default_inputs(def: &Workflow) -> Value {
    fill_defaults(&def.inputs, json!({}))
}

/// Completa `inputs` con los `default` del esquema para las claves ausentes.
fn fill_defaults(schema: &Value, mut inputs: Value) -> Value {
    if let (Some(properties), Some(map)) = (
        schema.get("properties").and_then(Value::as_object),
        inputs.as_object_mut(),
    ) {
        for (name, property) in properties {
            if let Some(default) = property.get("default")
                && !map.contains_key(name)
            {
                map.insert(name.clone(), default.clone());
            }
        }
    }
    inputs
}

impl Engine {
    pub fn new(
        workflows: Arc<dyn WorkflowStore>,
        runs: Arc<dyn RunStore>,
        host: Arc<dyn NodeHost>,
        catalog: Catalog,
        limits: EngineLimits,
    ) -> Self {
        let (events, _) = broadcast::channel(256);
        let (finished, finished_rx) = mpsc::unbounded_channel();
        let llm_slots = Arc::new(Semaphore::new(
            limits.max_parallel_llm.clamp(1, Semaphore::MAX_PERMITS),
        ));
        Self {
            inner: Arc::new(Inner {
                workflows,
                runs,
                host,
                catalog,
                limits,
                expr: Expressions::new(),
                slots: Mutex::new(HashMap::new()),
                llm_slots,
                state_gate: Mutex::new(()),
                app_events: broadcast::channel(64).0,
                pending: std::sync::Mutex::default(),
                parked: Arc::default(),
                closing: AtomicBool::new(false),
                events,
                finished,
                finished_rx: std::sync::Mutex::new(Some(finished_rx)),
            }),
        }
    }

    /// Cambios de estado de los runs. Un receptor lento se salta avisos: al
    /// recibir `Lagged`, volver a pedir el estado.
    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.inner.events.subscribe()
    }

    /// Runs reales que terminaron, en orden y sin pérdidas. El host lo usa
    /// para los hooks `workflow_finished` y `workflow_failed`; los runs en
    /// seco, ignorados, cancelados e interrumpidos no avisan. Solo hay un
    /// receptor: la segunda llamada devuelve `None`.
    pub fn finished(&self) -> Option<mpsc::UnboundedReceiver<FinishedRun>> {
        self.inner
            .finished_rx
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    /// Al arrancar la app: los runs que quedaron en cola o en marcha pasan a
    /// `interrupted`, y los que esperaban a la persona se vuelven a poner en
    /// espera (repiten lo que solo lee; los efectos hechos se reutilizan).
    /// Devuelve cuántos se interrumpieron. Necesita un runtime de Tokio.
    pub async fn recover(&self) -> Result<u64, StoreError> {
        let interrupted = self.inner.runs.interrupt_live(now_secs()).await?;
        for run in self.inner.runs.list_waiting().await? {
            self.relaunch(run).await?;
        }
        Ok(interrupted)
    }

    /// Vuelve a correr un run que quedó en espera. Si el workflow cambió o
    /// quedó un efecto sin confirmar, el run pasa a `interrupted`.
    async fn relaunch(&self, mut run: RunRecord) -> Result<(), StoreError> {
        let inner = &self.inner;
        let record = inner
            .workflows
            .get(&run.workflow_id)
            .await?
            .filter(|record| {
                record.summary.status != WorkflowStatus::Draft
                    && record.summary.current_version == run.version
                    && record.hash == run.hash
            });
        let steps = inner.runs.steps(&run.id).await?;
        let unconfirmed = steps.iter().any(|step| step.state == StepState::Running);
        let Some(record) = record.filter(|_| !unconfirmed) else {
            close_waiting(inner, &run.id).await;
            run.state = RunState::Interrupted;
            run.ended_at = Some(now_secs());
            run.error =
                Some("se reinició la app esperando tu respuesta y no se puede continuar".into());
            inner.runs.update_run(&run).await?;
            inner.emit(&run.workflow_id, &run.id);
            return Ok(());
        };
        let first_seq = steps.iter().map(|step| step.seq + 1).max().unwrap_or(0);
        let mut reuse = HashMap::new();
        let mut waiting_since = HashMap::new();
        for step in steps {
            match step.state {
                StepState::Completed | StepState::Reused => {
                    reuse.insert(step.path.clone(), step);
                }
                StepState::Waiting => {
                    waiting_since.insert(step.path.clone(), step.started_at);
                }
                _ => {}
            }
        }
        let probe = run.trigger.get("probe").and_then(exec::Probe::from_outputs);
        let workflow_id = run.workflow_id.clone();
        let run_id = run.id.clone();
        let prepared = Prepared {
            run,
            def: Arc::new(record.definition),
            pinned: BTreeMap::new(),
            until: None,
            reuse,
            probe,
            waiting_since,
            first_seq,
            holds_permit: false,
            parent: CancellationToken::new(),
        };
        let mut slots = inner.slots.lock().await;
        let token = CancellationToken::new();
        slots
            .entry(workflow_id)
            .or_default()
            .active
            .push((run_id, token.clone()));
        self.begin(prepared, None, token);
        Ok(())
    }

    /// Responde la pausa abierta en el paso `path` del run. `accept` en falso
    /// rechaza; `value` depende del tipo de pausa (ver `human.*` en el catálogo).
    ///
    /// # Errores
    /// Texto para la persona si no hay esa pausa (ya se respondió, venció o el
    /// run terminó) o si la respuesta no sirve; en ese caso sigue abierta.
    pub fn answer(
        &self,
        run_id: &str,
        path: &str,
        accept: bool,
        value: Value,
    ) -> Result<(), String> {
        const GONE: &str = "ese paso ya no está esperando una respuesta";
        let key = (run_id.to_owned(), path.to_owned());
        let mut pending = self
            .inner
            .pending
            .lock()
            .map_err(|_| "no se pudo leer la pausa".to_owned())?;
        let open = pending.get(&key).ok_or(GONE)?;
        let answered = human::resolve(&open.node_type, &open.params, accept, value)?;
        let open = pending.remove(&key).ok_or(GONE)?;
        open.sender.send(answered).map_err(|_| GONE.to_owned())
    }

    /// Cuántos runs automáticos están detenidos esperando a la persona.
    pub(crate) fn parked(&self) -> usize {
        self.inner.parked.load(Ordering::Relaxed)
    }

    /// Como [`Engine::run_to_end`], pero también vuelve cuando el run queda
    /// esperando a la persona (sigue vivo en segundo plano).
    pub async fn run_until_blocked(&self, request: StartRequest) -> Result<RunRecord, EngineError> {
        let mut events = self.subscribe();
        let lost = || EngineError::Store(StoreError::Storage("el run se perdió".into()));
        let (outcome, done) = self
            .start_inner(request, true, None, None, Admission::Standard)
            .await?;
        let run_id = match outcome {
            StartOutcome::Ignored { run } => return Ok(*run),
            StartOutcome::Started { run_id } | StartOutcome::Queued { run_id } => run_id,
        };
        let mut done = done.ok_or_else(lost)?;
        loop {
            tokio::select! {
                finished = &mut done => return finished.map_err(|_| lost()),
                event = events.recv() => {
                    if matches!(event, Err(broadcast::error::RecvError::Closed)) {
                        return done.await.map_err(|_| lost());
                    }
                    if let Some(run) = self.inner.runs.get_run(&run_id).await?
                        && run.state == RunState::WaitingForHuman
                    {
                        return Ok(run);
                    }
                }
            }
        }
    }

    /// Indica si hay un run en cola o en ejecución para `workflow_id`,
    /// incluidas pruebas en seco. El shell lo consulta antes de borrar.
    pub async fn has_live(&self, workflow_id: &str) -> bool {
        self.inner
            .slots
            .lock()
            .await
            .get(workflow_id)
            .is_some_and(|slot| {
                !slot.active.is_empty() || !slot.queue.is_empty() || !slot.previews.is_empty()
            })
    }

    /// Pide una ejecución y vuelve enseguida; el run sigue en segundo plano.
    ///
    /// # Errores
    /// Ver [`EngineError`]. Una ejecución en seco no consume la concurrencia ni
    /// los topes diarios y puede hacerse sobre un borrador.
    pub async fn start(&self, request: StartRequest) -> Result<StartOutcome, EngineError> {
        Ok(self
            .start_inner(request, false, None, None, Admission::Standard)
            .await?
            .0)
    }

    /// Como [`Engine::start`], pero espera a que el run termine y lo devuelve.
    pub async fn run_to_end(&self, request: StartRequest) -> Result<RunRecord, EngineError> {
        self.wait_for_run(request, None, None).await
    }

    /// Corre un disparo automático del planificador y espera a que termine.
    ///
    /// Solo arranca si `workflow_id` sigue `active` en su versión `version`:
    /// si la persona lo editó o pausó en el medio, el disparo se descarta.
    /// `trigger` es lo que verán las expresiones como `trigger.*`, y `probe`
    /// las salidas ya medidas de una sonda. Devuelve el registro final, también
    /// cuando el run se ignoró por concurrencia o topes.
    ///
    /// # Errores
    /// [`EngineError::NotApproved`] si la versión dejó de estar activa; el
    /// resto, los de [`Engine::start`].
    pub(crate) async fn run_automatic(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
        probe: Option<exec::Probe>,
    ) -> Result<RunRecord, EngineError> {
        self.wait_for_run(
            StartRequest {
                workflow_id: workflow_id.to_owned(),
                trigger,
                ..Default::default()
            },
            Some(version),
            probe,
        )
        .await
    }

    /// Admite el vencimiento Unix `at` del `trigger_id` para esta versión activa.
    /// Devuelve el canal del run ya registrado. `Deferred` si lo bloqueó un límite;
    /// un error de almacenamiento deja pendiente el vencimiento para otro tick.
    pub(crate) async fn start_scheduled(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
        store: &dyn scheduler::SchedulerStore,
        trigger_id: &str,
        at: u64,
    ) -> Result<oneshot::Receiver<RunRecord>, EngineError> {
        self.start_when_allowed(
            workflow_id,
            version,
            trigger,
            Admission::Scheduled(ScheduledStart {
                store,
                trigger_id,
                at,
            }),
        )
        .await
    }

    /// Admite el cambio de carpeta de `trigger` para la `version` activa de `workflow_id`.
    /// Devuelve el canal del run registrado, o `Deferred` si el vigilante debe conservar el evento.
    pub(crate) async fn start_file_watch(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
    ) -> Result<oneshot::Receiver<RunRecord>, EngineError> {
        self.start_when_allowed(workflow_id, version, trigger, Admission::FileWatch)
            .await
    }

    /// Admite un disparo retenido afuera del motor y devuelve su canal de finalización.
    async fn start_when_allowed(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
        admission: Admission<'_>,
    ) -> Result<oneshot::Receiver<RunRecord>, EngineError> {
        let request = StartRequest {
            workflow_id: workflow_id.into(),
            trigger,
            ..Default::default()
        };
        let (_, done) = self
            .start_inner(request, true, Some(version), None, admission)
            .await?;
        done.ok_or_else(|| EngineError::Store(StoreError::Storage("sin canal de resultado".into())))
    }

    /// Registra `message` en la traza de la carpeta como un run omitido, sin ejecutar nodos
    /// ni emitir hooks de finalización. Requiere que siga activa la `version` del workflow.
    pub(crate) async fn note_file_watch(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
        message: &str,
    ) -> Result<(), EngineError> {
        let request = StartRequest {
            workflow_id: workflow_id.into(),
            trigger,
            ..Default::default()
        };
        let mut run = self.prepare(request, Some(version)).await?.run;
        run.state = RunState::Ignored;
        run.ended_at = Some(run.started_at);
        run.error = Some(message.into());
        self.inner.runs.create_run(&run).await?;
        self.inner.emit(&run.workflow_id, &run.id);
        Ok(())
    }

    /// Como [`Engine::run_automatic`], pero el run recibe además las
    /// `inputs` dadas (el cuerpo validado de un webhook).
    pub(crate) async fn run_automatic_with_inputs(
        &self,
        workflow_id: &str,
        version: u32,
        trigger: Value,
        inputs: Value,
    ) -> Result<RunRecord, EngineError> {
        self.wait_for_run(
            StartRequest {
                workflow_id: workflow_id.to_owned(),
                trigger,
                inputs,
                ..Default::default()
            },
            Some(version),
            None,
        )
        .await
    }

    async fn wait_for_run(
        &self,
        request: StartRequest,
        active_version: Option<u32>,
        probe: Option<exec::Probe>,
    ) -> Result<RunRecord, EngineError> {
        let (outcome, done) = self
            .start_inner(request, true, active_version, probe, Admission::Standard)
            .await?;
        match (outcome, done) {
            (StartOutcome::Ignored { run }, _) => Ok(*run),
            (_, Some(done)) => done
                .await
                .map_err(|_| EngineError::Store(StoreError::Storage("el run se perdió".into()))),
            (_, None) => Err(EngineError::Store(StoreError::Storage(
                "sin canal de resultado".into(),
            ))),
        }
    }

    /// Cancela un run en marcha o en cola. `false` si no estaba vivo.
    pub async fn cancel(&self, run_id: &str) -> bool {
        let queued = {
            let mut slots = self.inner.slots.lock().await;
            let mut found = None;
            for slot in slots.values_mut() {
                if let Some((_, token)) = slot
                    .active
                    .iter()
                    .chain(&slot.previews)
                    .find(|(id, _)| id == run_id)
                {
                    token.cancel();
                    return true;
                }
                if let Some(position) = slot.queue.iter().position(|q| q.prepared.run.id == run_id)
                {
                    found = slot.queue.remove(position);
                    break;
                }
            }
            found
        };
        let Some(mut queued) = queued else {
            return false;
        };
        let run = &mut queued.prepared.run;
        run.state = RunState::Cancelled;
        run.ended_at = Some(now_secs());
        run.error = Some("cancelado antes de empezar".into());
        let _ = self.inner.runs.update_run(run).await;
        self.inner.emit(&run.workflow_id, &run.id);
        if let Some(done) = queued.done.take() {
            let _ = done.send(run.clone());
        }
        true
    }

    /// La app se está cerrando ([`Engine::shutdown`]).
    pub(crate) fn closing(&self) -> bool {
        self.inner.closing.load(Ordering::Acquire)
    }

    /// Corta lo que esté corriendo y no admite nada nuevo; vuelve cuando terminó o al cumplirse
    /// `limit`. Lo cortado y lo que estaba en cola queda `interrupted`, así se puede reintentar.
    /// Los runs que esperan a la persona no se tocan: siguen esperando al volver a abrir.
    pub async fn shutdown(&self, limit: Duration) {
        self.inner.closing.store(true, Ordering::Release);
        let waiting: HashSet<String> = self
            .inner
            .runs
            .list_waiting()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|run| run.id)
            .collect();
        let deadline = Instant::now() + limit;
        loop {
            let mut live = false;
            for slot in self.inner.slots.lock().await.values() {
                for (id, token) in slot.active.iter().chain(&slot.previews) {
                    if !waiting.contains(id) {
                        token.cancel();
                        live = true;
                    }
                }
            }
            if !live || Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Admite un request sobre sus cupos. `admission` distingue los disparos que
    /// pueden esperar cupo y los vencimientos que se confirman junto al run.
    async fn start_inner(
        &self,
        request: StartRequest,
        want_result: bool,
        active_version: Option<u32>,
        probe: Option<exec::Probe>,
        admission: Admission<'_>,
    ) -> Result<(StartOutcome, Option<oneshot::Receiver<RunRecord>>), EngineError> {
        let inner = &self.inner;
        let mut prepared = self.prepare(request, active_version).await?;
        // Un reintento conserva la medición del run original si no llega una nueva.
        prepared.probe = probe.or(prepared.probe);
        // Solo los disparos del planificador exigen versión activa y toman cupo.
        prepared.holds_permit = active_version.is_some();
        let (tx, rx) = oneshot::channel();
        let done = want_result.then_some(tx);
        let receiver = want_result.then_some(rx);
        let workflow_id = prepared.run.workflow_id.clone();
        let run_id = prepared.run.id.clone();

        // Serializa la admisión y el relevo de la cola junto con el registro.
        // Ningún nodo corre con este lock tomado.
        let mut slots = inner.slots.lock().await;
        // Se mira con el lock tomado: así `shutdown` ve todo lo que alcanzó a entrar.
        if self.closing() {
            return Err(EngineError::Closing);
        }
        let token = prepared.parent.child_token();
        if prepared.run.dry_run {
            inner.runs.create_run(&prepared.run).await?;
            slots
                .entry(workflow_id)
                .or_default()
                .previews
                .push((run_id.clone(), token.clone()));
            self.begin(prepared, done, token);
            return Ok((StartOutcome::Started { run_id }, receiver));
        }

        // Tope diario, sobre lo ya registrado.
        let day_ago = now_secs().saturating_sub(24 * 3600);
        let usage = inner.runs.usage_since(&workflow_id, day_ago).await?;
        if usage.runs >= inner.limits.max_runs_per_day
            || usage.tokens >= inner.limits.max_tokens_per_day
        {
            if !matches!(admission, Admission::Standard) {
                return Err(EngineError::Deferred);
            }
            let reason = if usage.runs >= inner.limits.max_runs_per_day {
                format!("tope diario de {} runs", inner.limits.max_runs_per_day)
            } else {
                format!("tope diario de {} tokens", inner.limits.max_tokens_per_day)
            };
            return self.ignore(prepared, reason, done, receiver).await;
        }

        enum Decision {
            Run,
            Queue,
            Ignore(String),
        }
        let concurrency: Concurrency = prepared.def.concurrency.clone();
        let slot = slots.entry(workflow_id.clone()).or_default();
        let decision = {
            let max = concurrency.max as usize;
            match concurrency.mode {
                ConcurrencyMode::Single if !slot.active.is_empty() => {
                    Decision::Ignore("ya hay un run en marcha (concurrencia `single`)".into())
                }
                ConcurrencyMode::Queued if !slot.active.is_empty() => {
                    if slot.queue.len() < max {
                        Decision::Queue
                    } else {
                        Decision::Ignore(format!("la cola de {max} está llena"))
                    }
                }
                ConcurrencyMode::Parallel if slot.active.len() >= max => {
                    Decision::Ignore(format!("ya hay {max} runs en paralelo"))
                }
                _ => Decision::Run,
            }
        };

        match decision {
            Decision::Run => {
                self.record_start(&prepared.run, admission).await?;
                if concurrency.mode == ConcurrencyMode::Restart {
                    for (_, active) in &slot.active {
                        active.cancel();
                    }
                }
                slot.active.push((run_id.clone(), token.clone()));
                self.begin(prepared, done, token);
                Ok((StartOutcome::Started { run_id }, receiver))
            }
            Decision::Queue => {
                prepared.run.state = RunState::Queued;
                self.record_start(&prepared.run, admission).await?;
                inner.emit(&workflow_id, &run_id);
                slot.queue.push_back(Queued { prepared, done });
                Ok((StartOutcome::Queued { run_id }, receiver))
            }
            Decision::Ignore(_) if !matches!(admission, Admission::Standard) => {
                Err(EngineError::Deferred)
            }
            Decision::Ignore(reason) => self.ignore(prepared, reason, done, receiver).await,
        }
    }

    /// Registra el run antes de ejecutarlo. Un vencimiento ya consumido devuelve `NotApproved`.
    async fn record_start(
        &self,
        run: &RunRecord,
        admission: Admission<'_>,
    ) -> Result<(), EngineError> {
        if let Admission::Scheduled(pending) = admission {
            if !pending
                .store
                .admit_trigger(
                    self.inner.runs.as_ref(),
                    run,
                    pending.trigger_id,
                    pending.at,
                )
                .await?
            {
                return Err(EngineError::NotApproved);
            }
        } else {
            self.inner.runs.create_run(run).await?;
        }
        Ok(())
    }

    /// Registra (si el workflow pide avisos) un disparo que no entró.
    async fn ignore(
        &self,
        prepared: Prepared,
        reason: String,
        done: Option<oneshot::Sender<RunRecord>>,
        receiver: Option<oneshot::Receiver<RunRecord>>,
    ) -> Result<(StartOutcome, Option<oneshot::Receiver<RunRecord>>), EngineError> {
        let mut run = prepared.run;
        run.state = RunState::Ignored;
        run.error = Some(reason);
        run.ended_at = Some(run.started_at);
        if prepared.def.concurrency.on_exceeded == OnExceeded::Warn {
            self.inner.runs.create_run(&run).await?;
            self.inner.emit(&run.workflow_id, &run.id);
        }
        if let Some(done) = done {
            let _ = done.send(run.clone());
        }
        Ok((StartOutcome::Ignored { run: Box::new(run) }, receiver))
    }

    /// Valida el pedido y arma el run: versión, entradas, pasos a reutilizar.
    async fn prepare(
        &self,
        request: StartRequest,
        active_version: Option<u32>,
    ) -> Result<Prepared, EngineError> {
        let payload_bytes = request.inputs.to_string().len()
            + request.trigger.to_string().len()
            + request
                .pinned
                .iter()
                .map(|(key, value)| key.len() + value.to_string().len())
                .sum::<usize>();
        if payload_bytes > crate::model::MAX_DEFINITION_BYTES {
            return Err(EngineError::InvalidInputs(
                "los datos del run superan 256 KiB".into(),
            ));
        }
        let inner = &self.inner;
        let record = inner
            .workflows
            .get(&request.workflow_id)
            .await?
            .ok_or(EngineError::NotFound)?;
        if active_version.is_some_and(|version| {
            record.summary.status != WorkflowStatus::Active
                || record.summary.current_version != version
        }) {
            return Err(EngineError::NotApproved);
        }
        let mut inputs = request.inputs;
        let mut trigger = request.trigger;
        let mut reuse = HashMap::new();
        let mut probe = None;
        let def = record.definition;
        let version = record.summary.current_version;
        let hash = record.hash;

        if let Some(previous_id) = &request.resume_from {
            let previous = inner
                .runs
                .get_run(previous_id)
                .await?
                .filter(|run| run.workflow_id == request.workflow_id)
                .ok_or(EngineError::RunNotFound)?;
            if previous.state.is_live() {
                return Err(EngineError::RunStillLive);
            }
            if previous.version != version
                || previous.hash != hash
                || previous.dry_run != request.dry_run
                || !matches!(
                    previous.state,
                    RunState::Failed | RunState::Interrupted | RunState::Cancelled
                )
                || (!inputs.is_null() && inputs != previous.inputs)
                || (!trigger.is_null() && trigger != previous.trigger)
            {
                return Err(EngineError::ResumeMismatch);
            }
            if inputs.is_null() {
                inputs = previous.inputs.clone();
            }
            if trigger.is_null() {
                trigger = previous.trigger.clone();
                // La medición de la sonda viaja en el disparador del run.
                probe = previous
                    .trigger
                    .get("probe")
                    .and_then(exec::Probe::from_outputs);
            }
            for step in inner.runs.steps(previous_id).await? {
                if step.state == StepState::Running {
                    return Err(EngineError::UnconfirmedEffect(step.path));
                }
                if matches!(step.state, StepState::Completed | StepState::Reused) {
                    reuse.insert(step.path.clone(), step);
                }
            }
        }

        if !request.dry_run && record.summary.status == WorkflowStatus::Draft {
            return Err(EngineError::NotApproved);
        }
        if let Some(issue) = validate(&def, &inner.catalog).into_iter().next() {
            return Err(EngineError::Invalid(format!(
                "{} ({})",
                issue.message, issue.path
            )));
        }
        // Las entradas ausentes toman el `default` de su esquema.
        let inputs = fill_defaults(
            &def.inputs,
            if inputs.is_null() { json!({}) } else { inputs },
        );
        check_inputs(&def, &inputs)?;
        let trigger = if trigger.is_null() {
            json!({"kind": "manual"})
        } else {
            trigger
        };
        let trigger_kind = trigger
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("manual")
            .to_owned();
        let run = RunRecord {
            id: uuid::Uuid::new_v4().to_string(),
            workflow_id: def.id.clone(),
            version,
            hash,
            trigger_kind,
            state: RunState::Running,
            dry_run: request.dry_run,
            inputs,
            trigger,
            output: Value::Null,
            error: None,
            started_at: now_secs(),
            ended_at: None,
            duration_ms: 0,
            tokens: 0,
            resumed_from: request.resume_from,
        };
        Ok(Prepared {
            run,
            def: Arc::new(def),
            pinned: request.pinned,
            until: request.until,
            reuse,
            probe,
            waiting_since: HashMap::new(),
            first_seq: 0,
            holds_permit: false,
            parent: request.cancel,
        })
    }

    /// Lanza un run que ya quedó registrado y tiene un lugar reservado.
    fn begin(
        &self,
        prepared: Prepared,
        done: Option<oneshot::Sender<RunRecord>>,
        cancel: CancellationToken,
    ) {
        let inner = Arc::clone(&self.inner);
        let workflow_id = prepared.run.workflow_id.clone();
        let run_id = prepared.run.id.clone();
        inner.emit(&workflow_id, &run_id);
        let engine = self.clone();
        tokio::spawn(async move {
            let outcome = AssertUnwindSafe(execute(Arc::clone(&engine.inner), prepared, cancel))
                .catch_unwind()
                .await;
            let record = match outcome {
                Ok(record) => Some(record),
                // Un pánico en un nodo no debe dejar el run «en marcha» para siempre.
                Err(_) => panic_record(&engine.inner, &run_id).await,
            };
            engine.release(&workflow_id, &run_id).await;
            if let (Some(done), Some(record)) = (done, record) {
                let _ = done.send(record);
            }
        });
    }

    /// Libera el lugar de un run terminado y arranca el siguiente en cola.
    ///
    async fn release(&self, workflow_id: &str, finished_run: &str) {
        let mut slots = self.inner.slots.lock().await;
        let Some(slot) = slots.get_mut(workflow_id) else {
            return;
        };
        slot.active.retain(|(id, _)| id != finished_run);
        slot.previews.retain(|(id, _)| id != finished_run);
        while slot.active.is_empty() && !self.closing() {
            let Some(mut queued) = slot.queue.pop_front() else {
                break;
            };
            let run = &mut queued.prepared.run;
            run.state = RunState::Running;
            run.started_at = now_secs();
            if let Err(error) = self.inner.runs.update_run(run).await {
                run.state = RunState::Failed;
                run.error = Some(error.to_string());
                run.ended_at = Some(now_secs());
                let _ = self.inner.runs.update_run(run).await;
                self.inner.emit(workflow_id, &run.id);
                if let Some(done) = queued.done {
                    let _ = done.send(run.clone());
                }
                continue;
            }
            let token = queued.prepared.parent.child_token();
            slot.active.push((run.id.clone(), token.clone()));
            self.begin(queued.prepared, queued.done, token);
        }
        if slot.active.is_empty() && slot.previews.is_empty() && slot.queue.is_empty() {
            slots.remove(workflow_id);
        }
    }
}
/// Cierra como canceladas las pausas que quedaron abiertas en la traza.
async fn close_waiting(inner: &Arc<Inner>, run_id: &str) {
    let Ok(steps) = inner.runs.steps(run_id).await else {
        return;
    };
    for mut step in steps {
        if step.state == StepState::Waiting {
            step.state = StepState::Cancelled;
            let _ = inner.runs.append_step(&step).await;
        }
    }
}

/// Marca como fallido un run cuyo nodo entró en pánico, para que no quede «en marcha».
async fn panic_record(inner: &Arc<Inner>, run_id: &str) -> Option<RunRecord> {
    let mut run = inner.runs.get_run(run_id).await.ok().flatten()?;
    run.state = RunState::Failed;
    run.error = Some("error interno del motor (un nodo entró en pánico)".into());
    run.ended_at = Some(now_secs());
    let _ = inner.runs.update_run(&run).await;
    inner.emit(&run.workflow_id, &run.id);
    inner.announce(&run);
    Some(run)
}
/// Valida `inputs` contra el JSON Schema del workflow, si declara uno.
fn check_inputs(def: &Workflow, inputs: &Value) -> Result<(), EngineError> {
    let Some(schema) = def.inputs.as_object().filter(|schema| !schema.is_empty()) else {
        return Ok(());
    };
    let validator = jsonschema::validator_for(&Value::Object(schema.clone())).map_err(|error| {
        EngineError::Invalid(format!("`inputs` no es un esquema válido: {error}"))
    })?;
    let errors: Vec<String> = validator
        .iter_errors(inputs)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(EngineError::InvalidInputs(errors.join("; ")))
    }
}

/// Corre un run de punta a punta y deja su registro final.
async fn execute(inner: Arc<Inner>, prepared: Prepared, cancel: CancellationToken) -> RunRecord {
    let Prepared {
        mut run,
        def,
        pinned,
        until,
        reuse,
        probe,
        waiting_since,
        first_seq,
        holds_permit,
        parent: _,
    } = prepared;
    let started = Instant::now();
    let shared = RunShared {
        run_id: run.id.clone(),
        cancel,
        clock: human::RunClock::new(started + inner.limits.run_timeout),
        state_lock: Mutex::new(()),
        waiting_since,
        parked: holds_permit.then(|| exec::Parked::new(Arc::clone(&inner.parked))),
        workflow_id: def.id.clone(),
        token_budget: def.permissions.llm.max_tokens_per_run,
        seq: AtomicU32::new(first_seq),
        step_budget: AtomicU32::new(inner.limits.max_steps),
        dry: run.dry_run,
        pinned,
        until,
        reuse,
        trace: TraceMode::History,
    };
    let body = exec::run_body(
        &inner,
        &shared,
        Arc::clone(&def),
        run.inputs.clone(),
        run.trigger.clone(),
        Vec::new(),
        String::new(),
        probe,
    );
    let result = tokio::select! {
        biased;
        () = shared.cancel.cancelled() => Err(Abort::Cancelled),
        () = shared.clock.wait() => Err(Abort::TimedOut),
        result = body => result,
    };

    if result.is_err() {
        // La espera se abandonó sin respuesta: que no quede abierta en la traza.
        close_waiting(&inner, &run.id).await;
    }
    run.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    run.ended_at = Some(now_secs());
    match result {
        Ok(output) => {
            run.state = RunState::Completed;
            run.output = util::clip(&output);
        }
        Err(Abort::Failed(message) | Abort::Infrastructure(message)) => {
            run.state = RunState::Failed;
            run.error = Some(message);
        }
        Err(Abort::Cancelled) if inner.closing.load(Ordering::Acquire) => {
            run.state = RunState::Interrupted;
            run.error = Some("se cerró la app antes de que terminara".into());
        }
        Err(Abort::Cancelled) => {
            run.state = RunState::Cancelled;
            run.error = Some("cancelado".into());
        }
        Err(Abort::TimedOut) => {
            run.state = RunState::Failed;
            run.error = Some(format!(
                "superó el plazo máximo de {} s",
                inner.limits.run_timeout.as_secs()
            ));
        }
        Err(Abort::Stop { .. }) => {
            // `run_body` ya convierte un stop en éxito o fallo; no debería llegar.
            run.state = RunState::Failed;
            run.error = Some("terminación inesperada".into());
        }
    }
    let _ = inner.runs.update_run(&run).await;
    if let Ok(Some(saved)) = inner.runs.get_run(&run.id).await {
        run.tokens = saved.tokens;
    }
    inner.emit(&run.workflow_id, &run.id);
    inner.announce(&run);
    run
}

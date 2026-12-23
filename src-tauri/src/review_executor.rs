//! Adaptador «flujo con modelo» del puerto `TaskExecutor`.
//!
//! Los planes aprobados por el usuario viven sólo en RAM, en el registro de
//! [`ReviewExecutor`]. El diff nunca se persiste ni viaja en el payload de la
//! tarea: el payload sólo lleva un id opaco de un solo uso.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use boetos_provider::{
    CallKind, CallMetrics, ProviderError, ReviewError, ReviewEvent, ReviewPlan, ReviewRun,
};
use boetos_review::{ChangeKind, SourceLocation, ValidatedReview, project_draft};
use boetos_tasks::{
    AttemptMetadata, ErrorCode, ExecutionObserver, ExecutionOutcome, ExecutionRequest,
    ExecutorCapabilities, Stage, TaskExecutor, TaskResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use ts_rs::TS;

mod supervised;
use supervised::SupervisedReviews;

/// Versión del esquema de `TaskResult` producido por este adaptador.
const OUTPUT_SCHEMA_VERSION: u16 = 1;
/// Limita el coste incluso con contextos pequeños y respuestas instantáneas.
/// A los grupos se suman como máximo una reparación y una consolidación.
const MAX_REVIEW_GROUPS: usize = 32;
const EMPTY_SELECTION_SUMMARY: &str =
    "La selección sólo contenía archivos omitidos; no se envió nada al proveedor.";

/// Caducidad y tope de los planes aprobados que esperan ejecución.
#[derive(Debug, Clone, Copy)]
pub struct PlanLimits {
    /// Tiempo máximo entre `register` y el inicio de la tarea.
    pub ttl: Duration,
    /// Máximo de planes simultáneos en RAM.
    pub max_plans: usize,
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self {
            ttl: Duration::from_secs(10 * 60),
            max_plans: 4,
        }
    }
}

/// No se pudo guardar el plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterError {
    /// El plan excede el presupuesto de subtareas; debe reducirse la selección.
    TooManyGroups,
    /// Se alcanzó el tope de planes pendientes.
    Full,
}

struct StoredPlan {
    plan: ReviewPlan,
    expires_at: Instant,
}

/// Ejecutor con modelo; con payload nulo delega en el simulador de la demo.
pub struct ReviewExecutor {
    simulated: boetos_tasks::SimulatedExecutor,
    plans: Mutex<HashMap<String, StoredPlan>>,
    limits: PlanLimits,
}

impl Default for ReviewExecutor {
    fn default() -> Self {
        Self::new(PlanLimits::default())
    }
}

impl ReviewExecutor {
    /// Crea un ejecutor con el registro vacío.
    pub fn new(limits: PlanLimits) -> Self {
        Self {
            simulated: boetos_tasks::SimulatedExecutor,
            plans: Mutex::new(HashMap::new()),
            limits,
        }
    }

    /// Reserva un plan para confirmar y devuelve su id opaco (UUID v4 aleatorio).
    /// Rechaza selecciones de más de 32 grupos o un registro sin capacidad.
    pub fn register(&self, plan: ReviewPlan) -> Result<String, RegisterError> {
        if plan.prepared().groups().len() > MAX_REVIEW_GROUPS {
            return Err(RegisterError::TooManyGroups);
        }
        let now = Instant::now();
        let mut plans = self.lock();
        plans.retain(|_, stored| stored.expires_at > now);
        if plans.len() >= self.limits.max_plans {
            return Err(RegisterError::Full);
        }
        let id = uuid::Uuid::new_v4().to_string();
        plans.insert(
            id.clone(),
            StoredPlan {
                plan,
                expires_at: now + self.limits.ttl,
            },
        );
        Ok(id)
    }

    /// Descarta un plan que el usuario no confirmó. `true` si existía.
    pub fn discard(&self, plan_id: &str) -> bool {
        self.lock().remove(plan_id).is_some()
    }

    /// Indica si el id corresponde a un plan vigente, sin consumirlo.
    pub fn contains(&self, plan_id: &str) -> bool {
        let now = Instant::now();
        self.lock()
            .get(plan_id)
            .is_some_and(|stored| stored.expires_at > now)
    }

    /// Payload que debe llevar `StartTaskInput` para ejecutar el plan.
    /// Llamarlo implica que el usuario confirmó el destino mostrado.
    pub fn payload(plan_id: &str) -> Value {
        json!({ "review_plan_id": plan_id, "acknowledged_destination": true })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, StoredPlan>> {
        self.plans.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Consumo único: el plan sale del registro aunque haya caducado.
    fn take(&self, plan_id: &str) -> Option<ReviewPlan> {
        let stored = self.lock().remove(plan_id)?;
        (stored.expires_at > Instant::now()).then_some(stored.plan)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanPayload {
    review_plan_id: String,
    acknowledged_destination: bool,
}

#[async_trait]
impl TaskExecutor for ReviewExecutor {
    fn capabilities(&self) -> ExecutorCapabilities {
        ExecutorCapabilities { streaming: true }
    }

    async fn execute(&self, request: ExecutionRequest) -> ExecutionOutcome {
        let started = Instant::now();
        if request.input.payload.is_null() {
            return self.simulated.execute(request).await;
        }
        // Un payload mal formado o sin confirmación no consume ningún plan.
        let Ok(payload) = serde_json::from_value::<PlanPayload>(request.input.payload.clone())
        else {
            return rejected();
        };
        if !payload.acknowledged_destination {
            return rejected();
        }
        let Some(plan) = self.take(&payload.review_plan_id) else {
            return rejected();
        };
        run_plan(plan, request, started).await
    }
}

/// Id desconocido, reutilizado, caducado o payload inválido: no se llama al
/// proveedor. `ErrorCode` no tiene un código de petición inválida; se usa
/// `provider_unavailable` («reintentar» exige un plan nuevo).
fn rejected() -> ExecutionOutcome {
    ExecutionOutcome::Failed(ErrorCode::ProviderUnavailable)
}

/// Evento propio, sin préstamos, para cruzar del callback síncrono al bucle async.
enum Event {
    Sending(Stage),
    Fragment(String),
    Verifying(CallMetrics),
}

/// Distingue el despacho delegado de una llamada directa y de la reducción.
/// La única reparación permitida conserva su propia etapa en ambos casos.
fn sending_stage(call: CallKind, divided: bool) -> Stage {
    match call {
        CallKind::Group { repair: true, .. } | CallKind::Consolidation { repair: true } => {
            Stage::Repairing
        }
        CallKind::Consolidation { .. } => Stage::Consolidating,
        CallKind::Group { .. } if divided => Stage::Delegating,
        CallKind::Group { .. } => Stage::Sending,
    }
}

/// Separación entre el texto legible de llamadas distintas.
const DRAFT_SEPARATOR: &str = "\n\n";

struct Pump<'a> {
    observer: &'a ExecutionObserver,
    last_stage: Option<Stage>,
    started: Instant,
    /// Bytes crudos recibidos en la llamada actual (nunca salen del host).
    call_bytes: Vec<u8>,
    /// Texto legible ya emitido de la llamada actual.
    shown: String,
    emitted_any: bool,
    separate_next: bool,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    first_token_ms: Option<u32>,
}

impl<'a> Pump<'a> {
    fn new(observer: &'a ExecutionObserver, started: Instant) -> Self {
        Self {
            observer,
            last_stage: None,
            started,
            call_bytes: Vec::new(),
            shown: String::new(),
            emitted_any: false,
            separate_next: false,
            input_tokens: None,
            output_tokens: None,
            first_token_ms: None,
        }
    }

    async fn stage(&mut self, stage: Stage) -> bool {
        if self.last_stage == Some(stage) {
            return true;
        }
        self.last_stage = Some(stage);
        self.observer.stage(stage).await
    }

    /// Acumula uso de tokens sin emitir nada (también al drenar tras cancelar).
    fn tally(&mut self, event: &Event) {
        if let Event::Verifying(metrics) = event
            && let Some(usage) = metrics.usage
        {
            *self.input_tokens.get_or_insert(0) += usage.input_tokens;
            *self.output_tokens.get_or_insert(0) += usage.output_tokens;
        }
    }

    /// `false` si la sesión se perdió (el observador ya no recibe).
    async fn forward(&mut self, event: Event) -> bool {
        self.tally(&event);
        match event {
            Event::Sending(stage) => {
                // Cada llamada vuelve a empezar: nuevo borrador y etapa forzada.
                self.last_stage = None;
                self.call_bytes.clear();
                self.shown.clear();
                self.separate_next = self.emitted_any;
                self.stage(stage).await
            }
            Event::Fragment(text) => {
                if self.first_token_ms.is_none() {
                    self.first_token_ms = Some(elapsed_ms(self.started));
                }
                self.call_bytes.extend_from_slice(text.as_bytes());
                if !self.stage(Stage::Streaming).await {
                    return false;
                }
                let readable = project_draft(&self.call_bytes).to_text();
                // Sólo se emite una extensión del texto ya mostrado; si la
                // proyección cambió de otra forma se espera a que se estabilice.
                let increment = readable
                    .strip_prefix(self.shown.as_str())
                    .filter(|increment| !increment.is_empty())
                    .map(str::to_owned);
                match increment {
                    Some(increment) => {
                        self.shown = readable;
                        let out = if std::mem::take(&mut self.separate_next) {
                            format!("{DRAFT_SEPARATOR}{increment}")
                        } else {
                            increment
                        };
                        self.emitted_any = true;
                        self.observer.provider_data(Some(out)).await
                    }
                    // Hubo datos del proveedor aunque no haya texto nuevo.
                    None => self.observer.provider_data(None).await,
                }
            }
            Event::Verifying(_) => self.stage(Stage::Verifying).await,
        }
    }

    /// Parche final de metadatos: tokens sumados de todas las llamadas.
    fn closing_metadata(&self) -> AttemptMetadata {
        let narrow = |value: Option<u64>| value.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
        AttemptMetadata {
            input_tokens: narrow(self.input_tokens),
            output_tokens: narrow(self.output_tokens),
            first_token_ms: self.first_token_ms,
            duration_ms: Some(elapsed_ms(self.started)),
            ..AttemptMetadata::default()
        }
    }
}

fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// Consume el plan confirmado. Las subtareas comparten el presupuesto del
/// intento y la pérdida de sesión cancela el árbol antes de publicar resultados.
async fn run_plan(
    plan: ReviewPlan,
    request: ExecutionRequest,
    started: Instant,
) -> ExecutionOutcome {
    let ExecutionRequest {
        ids,
        observer,
        cancellation,
        ..
    } = request;
    // Sólo datos de configuración: nunca credenciales ni contenido del diff.
    let info = plan.provider_info().metadata.clone();
    let opening = AttemptMetadata {
        provider_id: Some(info.provider),
        model: Some(info.model),
        prompt_version: Some(info.prompt_version),
        params: info
            .params
            .as_ref()
            .and_then(|params| serde_json::to_value(params).ok()),
        ..AttemptMetadata::default()
    };
    if !observer.metadata(opening).await {
        return ExecutionOutcome::LostSession;
    }
    // El hijo permite detener al proveedor si se pierde la sesión.
    let token = cancellation.child_token();
    let (sender, mut events) = mpsc::unbounded_channel::<Event>();
    let divided = plan.prepared().is_divided();
    if divided && !observer.stage(Stage::Planning).await {
        return ExecutionOutcome::LostSession;
    }
    let supervision = SupervisedReviews::approved(&plan);
    let run = async {
        let forward = move |event: ReviewEvent<'_>| {
            let event = match event {
                ReviewEvent::Sending(call) => Event::Sending(sending_stage(call, divided)),
                ReviewEvent::Fragment { text, .. } => Event::Fragment(text.to_owned()),
                ReviewEvent::Verifying(metrics) => Event::Verifying(metrics),
            };
            let _ = sender.send(event);
        };
        if divided {
            plan.run_supervised(&token, &supervision, forward).await
        } else {
            plan.run(&token, forward).await
        }
    };
    tokio::pin!(run);

    let mut pump = Pump::new(&observer, started);
    let mut lost = false;
    let result = loop {
        tokio::select! {
            biased;
            // No esperar a vaciar una cola de fragmentos si el usuario ya
            // canceló. Al soltar `run` también se suelta el despacho activo.
            () = cancellation.cancelled() => {
                token.cancel();
                break Err(ReviewError::Provider(ProviderError::Cancelled));
            }
            Some(event) = events.recv(), if !lost => {
                if !pump.forward(event).await {
                    lost = true;
                    token.cancel();
                }
            }
            result = &mut run => break result,
        }
    };

    if lost {
        return ExecutionOutcome::LostSession;
    }
    // Un resultado tardío nunca se entrega como completado.
    // Los eventos finales (p. ej. `Verifying`) aún pueden estar en cola.
    while let Ok(event) = events.try_recv() {
        if cancellation.is_cancelled() {
            // Nunca proyectar borradores que quedaron en cola al cancelar.
            pump.tally(&event);
        } else if !pump.forward(event).await {
            return ExecutionOutcome::LostSession;
        }
    }
    // Los metadatos de cierre se informan también si el intento falla.
    if !observer.metadata(pump.closing_metadata()).await && !cancellation.is_cancelled() {
        return ExecutionOutcome::LostSession;
    }
    if cancellation.is_cancelled() {
        return ExecutionOutcome::Cancelled;
    }
    match result {
        Ok(review) => match build_result(&review, &plan, &ids) {
            Ok(result) => ExecutionOutcome::Completed(result),
            Err(Unrepresentable) => ExecutionOutcome::Failed(ErrorCode::InvalidOutput),
        },
        Err(ReviewError::Provider(ProviderError::Cancelled)) => ExecutionOutcome::Cancelled,
        Err(error) => ExecutionOutcome::Failed(classify(&error)),
    }
}

/// Tabla de errores clasificados de ARCHITECTURE.md. `invalid_configuration`
/// (ajustes o grabación incompatibles) no tiene código propio: se informa como
/// `provider_unavailable`.
fn classify(error: &ReviewError) -> ErrorCode {
    match error {
        ReviewError::InvalidOutput { .. } => ErrorCode::InvalidOutput,
        ReviewError::Provider(error) => match error {
            ProviderError::AuthRequired | ProviderError::AccountNotEligible => {
                ErrorCode::AuthRequired
            }
            ProviderError::UsageLimited { .. } => ErrorCode::UsageLimited,
            ProviderError::ProviderTimeout => ErrorCode::ProviderTimeout,
            ProviderError::ContextExceeded => ErrorCode::ContextExceeded,
            ProviderError::ContentRejected => ErrorCode::ContentRejected,
            ProviderError::InvalidOutput => ErrorCode::InvalidOutput,
            ProviderError::ProviderUnavailable
            | ProviderError::InvalidConfiguration
            | ProviderError::Cancelled => ErrorCode::ProviderUnavailable,
        },
    }
}

// ---------------------------------------------------------------------------
// Forma del `TaskResult` que escribe este adaptador y que lee el panel.
// ---------------------------------------------------------------------------

/// Idioma de la salida.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub enum ReviewLanguage {
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "en")]
    En,
}

/// Cambio descrito por la revisión; `refs` son ids presentes en `TaskResult.references`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewChange {
    pub title: String,
    pub detail: String,
    pub refs: Vec<String>,
}

/// Riesgo señalado por la revisión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewRisk {
    pub detail: String,
    pub refs: Vec<String>,
}

/// Revisión validada: una sola o la consolidación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewOutputBody {
    pub language: ReviewLanguage,
    pub summary: String,
    pub changes: Vec<ReviewChange>,
    pub risks: Vec<ReviewRisk>,
}

/// Varios grupos validados sin consolidación (no cupo en el contexto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewGroupsBody {
    pub groups: Vec<ReviewOutputBody>,
    pub consolidation_over_budget: bool,
}

/// Selección sin material revisable: no se llamó al proveedor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewEmptyBody {
    pub summary: String,
}

/// Contenido de `TaskResult.result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum ReviewResultBody {
    Output(ReviewOutputBody),
    Groups(ReviewGroupsBody),
    Empty(ReviewEmptyBody),
}

/// Tipo de cambio de un archivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReviewChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

/// Rango de líneas inclusivo, base 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewLineRange {
    pub start: u32,
    pub end: u32,
}

/// Ubicación resuelta por Rust para un id citado; elemento de `TaskResult.references`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewReference {
    pub id: String,
    pub kind: ReviewChangeKind,
    pub path: String,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub old_lines: Option<ReviewLineRange>,
    pub new_lines: Option<ReviewLineRange>,
    pub truncated: bool,
}

/// Hallazgo bloqueante de la primera validación (antes de reparar).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewValidationIssue {
    Schema {
        message: String,
    },
    EmptyText {
        field: String,
    },
    MissingReferences {
        field: String,
    },
    UnknownReference {
        field: String,
        id: String,
    },
    DeclaredLanguage {
        expected: ReviewLanguage,
        actual: ReviewLanguage,
    },
    DetectedLanguage {
        field: String,
        expected: ReviewLanguage,
        detected: Option<String>,
    },
}

/// Hallazgo no bloqueante adjunto a un resultado aceptado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewValidationWarning {
    DiscardedReference {
        field: String,
        id: String,
    },
    UncitedFiles {
        paths: Vec<String>,
    },
    TextTooLong {
        #[ts(type = "number")]
        actual: usize,
        #[ts(type = "number")]
        limit: usize,
    },
}

/// Informe de validación de una revisión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewValidationReport {
    pub repair_used: bool,
    pub initial_issues: Vec<ReviewValidationIssue>,
    pub warnings: Vec<ReviewValidationWarning>,
}

/// Llamada al proveedor a la que corresponden unas métricas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewCallKind {
    Group {
        #[ts(type = "number")]
        index: usize,
        repair: bool,
    },
    Consolidation {
        repair: bool,
    },
}

/// Tokens informados por el proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewTokenUsage {
    #[ts(type = "number")]
    pub input_tokens: u64,
    #[ts(type = "number")]
    pub output_tokens: u64,
}

/// Métricas de una llamada al proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewCallMetrics {
    pub call: ReviewCallKind,
    pub usage: Option<ReviewTokenUsage>,
    #[ts(type = "number | null")]
    pub first_token_ms: Option<u64>,
    #[ts(type = "number | null")]
    pub duration_ms: Option<u64>,
}

/// Contenido de `TaskResult.validation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewValidation {
    /// Ausente en resultados históricos o revisiones directas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub subtasks: Option<Vec<ReviewSubtask>>,
    pub repair_used: bool,
    pub groups: Vec<ReviewValidationReport>,
    pub consolidation: Option<ReviewValidationReport>,
    pub consolidation_over_budget: bool,
    pub calls: Vec<ReviewCallMetrics>,
}

/// Registro de una subtarea validada. Los identificadores de fragmento se
/// resuelven dentro del intento; no se guardan el diff ni borradores del modelo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewSubtask {
    pub task_id: String,
    pub attempt_id: String,
    pub index: u32,
    pub allowed_refs: Vec<String>,
    pub cited_refs: Vec<String>,
    pub summary: String,
}

/// Motivo por el que se excluyó contenido de la entrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReviewOmissionReason {
    Binary,
    Lockfile,
    Generated,
    Minified,
    Vendored,
    HunkTruncated,
    OverBudget,
}

/// Elemento de `TaskResult.omissions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReviewOmission {
    pub path: String,
    pub reason: ReviewOmissionReason,
    pub reference: Option<String>,
}

/// La salida validada no se pudo representar con los tipos de arriba.
struct Unrepresentable;

/// Pasa un valor ya validado por Rust a su tipo de contrato sin reescribirlo a mano.
fn transcode<T: serde::de::DeserializeOwned>(value: &impl Serialize) -> Result<T, Unrepresentable> {
    let value = serde_json::to_value(value).map_err(|_| Unrepresentable)?;
    serde_json::from_value(value).map_err(|_| Unrepresentable)
}

fn to_value(value: &impl Serialize) -> Result<Value, Unrepresentable> {
    serde_json::to_value(value).map_err(|_| Unrepresentable)
}

/// Serializa la revisión y enlaza cada salida validada con el grupo del plan y
/// el intento padre. Rechaza discrepancias de cardinalidad o índices fuera de rango.
fn build_result(
    run: &ReviewRun,
    plan: &ReviewPlan,
    ids: &boetos_tasks::StartedTask,
) -> Result<TaskResult, Unrepresentable> {
    let approved = plan.prepared().groups();
    if approved.len() != run.groups.len() {
        return Err(Unrepresentable);
    }
    let subtasks = if approved.len() > 1 {
        let mut records = Vec::with_capacity(approved.len());
        for (index, (group, review)) in approved.iter().zip(&run.groups).enumerate() {
            records.push(ReviewSubtask {
                task_id: ids.task_id.clone(),
                attempt_id: ids.attempt_id.clone(),
                index: index.try_into().map_err(|_| Unrepresentable)?,
                allowed_refs: group
                    .manifest()
                    .iter()
                    .flat_map(|file| file.hunks.iter().cloned())
                    .collect(),
                cited_refs: review.references().keys().cloned().collect(),
                summary: review.output().summary.clone(),
            });
        }
        Some(records)
    } else {
        None
    };
    let primary = run.consolidated.as_ref().or(match run.groups.as_slice() {
        [only] => Some(only),
        _ => None,
    });
    let (summary, body) = match primary {
        Some(review) => (
            review.output().summary.clone(),
            ReviewResultBody::Output(transcode(review.output())?),
        ),
        None if run.groups.is_empty() => (
            EMPTY_SELECTION_SUMMARY.to_owned(),
            ReviewResultBody::Empty(ReviewEmptyBody {
                summary: EMPTY_SELECTION_SUMMARY.to_owned(),
            }),
        ),
        None => (
            run.groups
                .iter()
                .map(|group| group.output().summary.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            ReviewResultBody::Groups(ReviewGroupsBody {
                groups: run
                    .groups
                    .iter()
                    .map(|group| transcode(group.output()))
                    .collect::<Result<_, _>>()?,
                consolidation_over_budget: run.consolidation_over_budget,
            }),
        ),
    };

    // Unión de ubicaciones resueltas por Rust; los ids son globales al diff.
    let mut locations: BTreeMap<&str, &SourceLocation> = BTreeMap::new();
    for review in run.groups.iter().chain(run.consolidated.as_ref()) {
        for (id, location) in review.references() {
            locations.insert(id, location);
        }
    }
    let references: Vec<ReviewReference> = locations
        .into_iter()
        .map(|(id, location)| reference(id, location))
        .collect();

    let report = |review: &ValidatedReview| transcode::<ReviewValidationReport>(review.report());
    let validation = ReviewValidation {
        subtasks,
        repair_used: run
            .groups
            .iter()
            .chain(run.consolidated.as_ref())
            .any(|review| review.report().repair_used),
        groups: run.groups.iter().map(report).collect::<Result<_, _>>()?,
        consolidation: run.consolidated.as_ref().map(report).transpose()?,
        consolidation_over_budget: run.consolidation_over_budget,
        calls: run.calls.iter().map(transcode).collect::<Result<_, _>>()?,
    };
    let omissions: Vec<ReviewOmission> = run
        .omissions
        .iter()
        .map(transcode)
        .collect::<Result<_, _>>()?;

    Ok(TaskResult {
        output_schema_version: OUTPUT_SCHEMA_VERSION,
        summary,
        result: to_value(&body)?,
        references: to_value(&references)?,
        validation: to_value(&validation)?,
        omissions: to_value(&omissions)?,
    })
}

fn reference(id: &str, location: &SourceLocation) -> ReviewReference {
    let range = |lines: &Option<std::ops::RangeInclusive<u32>>| {
        lines.as_ref().map(|lines| ReviewLineRange {
            start: *lines.start(),
            end: *lines.end(),
        })
    };
    ReviewReference {
        id: id.to_owned(),
        kind: match location.kind {
            ChangeKind::Added => ReviewChangeKind::Added,
            ChangeKind::Modified => ReviewChangeKind::Modified,
            ChangeKind::Deleted => ReviewChangeKind::Deleted,
            ChangeKind::Renamed => ReviewChangeKind::Renamed,
            ChangeKind::Copied => ReviewChangeKind::Copied,
        },
        path: location.path.clone(),
        old_path: location.old_path.clone(),
        new_path: location.new_path.clone(),
        old_lines: range(&location.old_lines),
        new_lines: range(&location.new_lines),
        truncated: location.truncated,
    }
}

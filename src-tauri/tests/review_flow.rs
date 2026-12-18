//! Pruebas headless del flujo real `ReviewExecutor` + `TaskService` en el host
//! de escritorio, con respuestas grabadas (`RecordedProvider`): sin red, sin
//! claves y sin ventanas.
//!
//! Cobertura: la preparación de un diff dividido en dos grupos (plan dividido
//! → `Planning`), el despacho supervisado de cada subtarea (`Delegating`), la
//! consolidación (`Consolidating`), el resultado consolidado con referencias
//! válidas y subregistros por subtarea, la confirmación del destino antes de
//! llamar al proveedor y la cancelación durante una subtarea sin resultado
//! tardío. Las etapas se observan por el canal de actividad del servicio, que
//! es la misma fuente que alimenta el centro de actividad del panel.

use std::{collections::HashSet, fmt::Write as _, sync::Arc, time::Duration};

use async_trait::async_trait;
use boetos::review_executor::{
    PlanLimits, ReviewCallKind, ReviewChangeKind, ReviewExecutor, ReviewLanguage, ReviewLineRange,
    ReviewOmission, ReviewOmissionReason, ReviewReference, ReviewResultBody, ReviewSubtask,
    ReviewTokenUsage, ReviewValidation,
};
use boetos_provider::{
    CancellationToken, Destination, ModelProvider, PROMPT_VERSION, ProviderError, ProviderInfo,
    RecordedProvider, RecordingStep, ReviewConfig, ReviewCoordinator, ReviewDraft, ReviewInput,
    ReviewPlan,
};
use boetos_review::Language;
use boetos_tasks::{
    ActivityEvent, AttemptState, ErrorCode, EventType, MemoryRepository, Stage, StartTaskInput,
    Task, TaskExecutor, TaskService, TimeLimits,
};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

/// Diff dividido en dos grupos: dos archivos con sustituciones grandes, más un
/// lockfile que la preparación excluye (una omisión por grupo de presupuesto).
/// Es el mismo patrón de `crates/boetos-provider/tests/coordinator.rs`.
fn patch() -> String {
    let mut patch = String::new();
    for name in ["first.txt", "second.txt"] {
        writeln!(
            patch,
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+{}",
            "new ".repeat(550)
        )
        .unwrap();
        if name == "first.txt" {
            patch.push_str("@@ -3 +3 @@\n-before\n+after\n");
        }
    }
    patch.push_str(LOCKFILE);
    patch
}

const LOCKFILE: &str = "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n";
const SUMMARY: &str = "The change updates the label shown to readers. It keeps the existing format for the surrounding text.";

/// Respuesta validable que cita exactamente `refs`.
fn response(refs: &[&str]) -> Value {
    json!({
        "language": "en",
        "summary": SUMMARY,
        "changes": [{
            "title": "Update the label",
            "detail": "The revised text is displayed in the same position.",
            "refs": refs
        }],
        "risks": []
    })
}

/// Un paso grabado con uso de tokens conocido (100 de entrada, 25 de salida).
fn step(turn: &str, output: &str) -> Value {
    json!({
        "turn": turn,
        "reply": {
            "fragments": [output],
            "usage": { "input_tokens": 100, "output_tokens": 25 }
        }
    })
}

/// Guion completo del intento dividido: dos subtareas y la consolidación.
fn script() -> Vec<Value> {
    vec![
        step("group", &response(&["F1:H1"]).to_string()),
        step("group", &response(&["F2:H1"]).to_string()),
        step("consolidation", &response(&["F1:H1", "F2:H1"]).to_string()),
    ]
}

/// Adaptador grabado con ventana de 10 000 tokens para dividir el diff en dos.
fn recorded(script: Vec<Value>) -> Arc<RecordedProvider> {
    let steps: Vec<RecordingStep> = serde_json::from_value(Value::Array(script)).unwrap();
    Arc::new(
        RecordedProvider::from_sequence("recorded-test", 10_000, PROMPT_VERSION, steps).unwrap(),
    )
}

/// Plan real del diff dividido en dos grupos, ya preparado sin red.
fn divided_plan(provider: Arc<dyn ModelProvider>) -> ReviewPlan {
    let plan = ReviewCoordinator::new(provider, ReviewConfig::new(Language::English))
        .prepare(&patch())
        .unwrap();
    assert_eq!(plan.prepared().groups().len(), 2, "el diff debe dividirse");
    plan
}

/// Servicio de tareas real con el ejecutor de revisión inyectado y el plan ya
/// registrado. Devuelve también el ejecutor para comprobar el registro.
fn fixture(provider: Arc<dyn ModelProvider>) -> (TaskService, Arc<ReviewExecutor>, String) {
    let executor = Arc::new(ReviewExecutor::new(PlanLimits::default()));
    let plan_id = executor.register(divided_plan(provider)).unwrap();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::clone(&executor) as Arc<dyn TaskExecutor>,
        TimeLimits::default(),
    );
    (service, executor, plan_id)
}

/// Entrada de tarea del host: payload con destino confirmado.
fn task_input(plan_id: &str) -> StartTaskInput {
    StartTaskInput {
        objective: "Resumen de diff".into(),
        payload: ReviewExecutor::payload(plan_id),
        retry_key: None,
    }
}

/// Espera a que el intento alcance un estado terminal (sondeo del almacén,
/// como hace el panel entre eventos).
async fn finished(service: &TaskService, task_id: &str) -> Task {
    for _ in 0..500 {
        if let Some(task) = service.get_task(task_id).await.unwrap()
            && task
                .attempts
                .last()
                .is_some_and(|attempt| attempt.state.is_terminal())
        {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("la tarea no terminó");
}

/// Drena el canal de actividad: todos los eventos ya publicados, en orden.
fn drain(activity: &mut broadcast::Receiver<ActivityEvent>) -> Vec<ActivityEvent> {
    let mut events = Vec::new();
    while let Ok(event) = activity.try_recv() {
        events.push(event);
    }
    events
}

/// Etapas publicadas en orden; `None` sólo si el intento ya no está en curso.
fn stage_sequence(events: &[ActivityEvent]) -> Vec<Option<Stage>> {
    events
        .iter()
        .filter(|event| event.event_type == EventType::StageChanged)
        .map(|event| event.stage)
        .collect()
}

/// Estados terminales y de ciclo publicados en orden.
fn state_sequence(events: &[ActivityEvent]) -> Vec<AttemptState> {
    events
        .iter()
        .filter(|event| event.event_type == EventType::StateChanged)
        .map(|event| event.state)
        .collect()
}

/// Recibe eventos hasta observar `stage` y devuelve todo lo consumido,
/// incluido el evento coincidente. Falla si no llega en 5 segundos.
async fn wait_stage(
    activity: &mut broadcast::Receiver<ActivityEvent>,
    stage: Stage,
) -> Vec<ActivityEvent> {
    let mut seen = Vec::new();
    let wait = async {
        loop {
            match activity.recv().await {
                Ok(event) => {
                    let matched = event.stage == Some(stage);
                    seen.push(event);
                    if matched {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => (),
                Err(broadcast::error::RecvError::Closed) => {
                    panic!("canal de actividad cerrado")
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("la etapa esperada no llegó");
    seen
}

#[tokio::test]
async fn a_divided_review_reports_planning_delegating_and_consolidating_with_valid_references() {
    let (service, _executor, plan_id) = fixture(recorded(script()));
    let mut activity = service.subscribe_activity();
    let mut stream = service.subscribe_stream();

    let started = service
        .start_task("solicitud".into(), task_input(&plan_id))
        .await
        .unwrap();
    let task = finished(&service, &started.task_id).await;
    let events = drain(&mut activity);

    // Progresión de estados y etapas del intento dividido completo.
    assert_eq!(
        state_sequence(&events),
        [
            AttemptState::Queued,
            AttemptState::Running,
            AttemptState::Completed
        ],
        "{events:?}"
    );
    assert_eq!(
        stage_sequence(&events),
        [
            Some(Stage::PreparingInput),
            // Plan dividido: planificación antes de delegar.
            Some(Stage::Planning),
            // Subtarea 0 y 1: despacho, texto en vivo y validación.
            Some(Stage::Delegating),
            Some(Stage::Streaming),
            Some(Stage::Verifying),
            Some(Stage::Delegating),
            Some(Stage::Streaming),
            Some(Stage::Verifying),
            // Reducción de las dos salidas parciales.
            Some(Stage::Consolidating),
            Some(Stage::Streaming),
            Some(Stage::Verifying),
        ],
        "{events:?}"
    );

    // El resultado consolidado es la salida primaria del intento.
    let attempt = task.attempts.last().unwrap();
    assert_eq!(attempt.state, AttemptState::Completed, "{attempt:?}");
    let result = attempt.result.as_ref().unwrap();
    assert_eq!(result.output_schema_version, 1);
    assert_eq!(result.summary, SUMMARY);

    let ReviewResultBody::Output(body) =
        serde_json::from_value::<ReviewResultBody>(result.result.clone()).unwrap()
    else {
        panic!(
            "se esperaba la consolidación, no grupos sueltos: {:?}",
            result.result
        )
    };
    assert_eq!(body.language, ReviewLanguage::En);
    assert_eq!(body.summary, SUMMARY);
    assert_eq!(body.changes.len(), 1);
    assert_eq!(body.changes[0].refs, ["F1:H1", "F2:H1"]);
    assert!(body.risks.is_empty());

    // Referencias válidas: cada cita resuelve a una ubicación del diff y la
    // unión de ubicaciones cubre exactamente las citadas por los grupos.
    let references: Vec<ReviewReference> =
        serde_json::from_value(result.references.clone()).unwrap();
    assert_eq!(
        references.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["F1:H1", "F2:H1"]
    );
    for reference in &references {
        assert!(!reference.truncated, "{reference:?}");
        assert_eq!(reference.kind, ReviewChangeKind::Modified);
        match reference.id.as_str() {
            "F1:H1" => {
                assert_eq!(reference.path, "first.txt");
                assert_eq!(
                    reference.new_lines,
                    Some(ReviewLineRange { start: 1, end: 1 })
                );
            }
            "F2:H1" => {
                assert_eq!(reference.path, "second.txt");
                assert_eq!(
                    reference.new_lines,
                    Some(ReviewLineRange { start: 1, end: 1 })
                );
            }
            other => panic!("referencia inesperada {other}"),
        }
    }
    let ids: HashSet<&str> = references.iter().map(|r| r.id.as_str()).collect();
    let cited = body
        .changes
        .iter()
        .flat_map(|change| change.refs.iter())
        .chain(body.risks.iter().flat_map(|risk| risk.refs.iter()));
    for id in cited {
        assert!(ids.contains(id.as_str()), "cita sin referencia: {id}");
    }

    // Validación: una reparación por grupo nunca se usó y cada llamada quedó
    // registrada con su uso; las subtareas citan dentro de lo permitido.
    let validation: ReviewValidation = serde_json::from_value(result.validation.clone()).unwrap();
    assert!(!validation.repair_used);
    assert_eq!(validation.groups.len(), 2);
    assert!(validation.consolidation.is_some());
    assert!(!validation.consolidation_over_budget);
    assert_eq!(
        validation
            .calls
            .iter()
            .map(|call| call.call)
            .collect::<Vec<_>>(),
        [
            ReviewCallKind::Group {
                index: 0,
                repair: false
            },
            ReviewCallKind::Group {
                index: 1,
                repair: false
            },
            ReviewCallKind::Consolidation { repair: false },
        ]
    );
    assert!(validation.calls.iter().all(|call| {
        call.usage
            == Some(ReviewTokenUsage {
                input_tokens: 100,
                output_tokens: 25,
            })
    }));
    let subtasks: Vec<ReviewSubtask> = validation.subtasks.expect("subtareas registradas");
    assert_eq!(subtasks.len(), 2);
    for (index, subtask) in subtasks.iter().enumerate() {
        assert_eq!(subtask.index, index as u32, "{subtask:?}");
        assert_eq!(subtask.task_id, started.task_id, "{subtask:?}");
        assert_eq!(subtask.attempt_id, started.attempt_id, "{subtask:?}");
        assert_eq!(subtask.summary, SUMMARY, "{subtask:?}");
    }
    // Sin cruce entre grupos: el permiso y las citas de cada subtarea quedan
    // dentro de los archivos de su propio grupo.
    assert_eq!(subtasks[0].allowed_refs, ["F1:H1", "F1:H2"]);
    assert_eq!(subtasks[0].cited_refs, ["F1:H1"]);
    assert!(
        subtasks[0]
            .allowed_refs
            .iter()
            .chain(&subtasks[0].cited_refs)
            .all(|id| id.starts_with("F1:")),
        "el grupo 0 no debe ver referencias del grupo 1: {subtasks:?}"
    );
    assert_eq!(subtasks[1].allowed_refs, ["F2:H1"]);
    assert_eq!(subtasks[1].cited_refs, ["F2:H1"]);
    assert!(
        subtasks[1]
            .allowed_refs
            .iter()
            .chain(&subtasks[1].cited_refs)
            .all(|id| id.starts_with("F2:")),
        "el grupo 1 no debe ver referencias del grupo 0: {subtasks:?}"
    );
    // Toda cita de una subtarea está dentro de su propio permiso.
    for subtask in &subtasks {
        assert!(
            subtask
                .cited_refs
                .iter()
                .all(|id| subtask.allowed_refs.contains(id)),
            "cita fuera del permiso de la subtarea: {subtask:?}"
        );
    }

    // El lockfile excluido viaja como omisión, no como referencia.
    let omissions: Vec<ReviewOmission> = serde_json::from_value(result.omissions.clone()).unwrap();
    assert_eq!(omissions.len(), 1);
    assert_eq!(omissions[0].path, "Cargo.lock");
    assert_eq!(omissions[0].reason, ReviewOmissionReason::Lockfile);
    assert_eq!(omissions[0].reference, None);

    // Metadatos del intento: atribución del proveedor grabado y uso total.
    assert_eq!(attempt.metadata.provider_id.as_deref(), Some("recorded"));
    assert_eq!(attempt.metadata.model.as_deref(), Some("recorded-test"));
    assert_eq!(
        attempt.metadata.prompt_version.as_deref(),
        Some(PROMPT_VERSION)
    );
    assert_eq!(
        (
            attempt.metadata.input_tokens,
            attempt.metadata.output_tokens
        ),
        (Some(300), Some(75))
    );
    assert!(attempt.metadata.first_token_ms.is_some());
    assert!(attempt.metadata.duration_ms.is_some());

    // El borrador proyectado es texto legible de las tres llamadas, sin JSON crudo.
    let mut draft = String::new();
    while let Ok(chunk) = stream.try_recv() {
        assert_eq!(chunk.task_id, started.task_id);
        assert_eq!(chunk.attempt_id, started.attempt_id);
        draft.push_str(&chunk.text);
    }
    assert!(!draft.is_empty());
    for forbidden in ['{', '}', '"'] {
        assert!(
            !draft.contains(forbidden),
            "el stream contiene {forbidden:?}"
        );
    }
}

#[tokio::test]
async fn an_unacknowledged_destination_never_reaches_the_provider_and_the_plan_survives() {
    let provider = recorded(script());
    let plan = divided_plan(Arc::clone(&provider) as Arc<dyn ModelProvider>);
    // Destino confirmado antes de registrar: la grabación es local, sin red.
    assert_eq!(plan.provider_info().destination, Destination::Offline);
    assert_eq!(plan.provider_info().context_window, 10_000);

    let executor = Arc::new(ReviewExecutor::new(PlanLimits::default()));
    let plan_id = executor.register(plan).unwrap();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::clone(&executor) as Arc<dyn TaskExecutor>,
        TimeLimits::default(),
    );

    // Sin confirmación del destino el intento falla antes del proveedor.
    let rejected = StartTaskInput {
        objective: "Resumen de diff".into(),
        payload: json!({ "review_plan_id": plan_id, "acknowledged_destination": false }),
        retry_key: None,
    };
    let started = service
        .start_task("solicitud".into(), rejected)
        .await
        .unwrap();
    let task = finished(&service, &started.task_id).await;
    let attempt = task.attempts.last().unwrap();
    assert_eq!(attempt.state, AttemptState::Failed, "{attempt:?}");
    assert_eq!(attempt.error_code, Some(ErrorCode::ProviderUnavailable));
    assert!(attempt.result.is_none());
    assert_eq!(
        provider.unused_steps(),
        3,
        "el proveedor no debe recibir nada"
    );

    // El rechazo no consume el plan: con destino confirmado corre completo.
    assert!(executor.contains(&plan_id));
    let started = service
        .start_task("solicitud-2".into(), task_input(&plan_id))
        .await
        .unwrap();
    let task = finished(&service, &started.task_id).await;
    assert_eq!(task.attempts.last().unwrap().state, AttemptState::Completed);
    assert_eq!(provider.unused_steps(), 0, "el guion completo se consumió");
}

/// Grabación con una puerta: la subtarea queda en vuelo hasta que la prueba la
/// libera, para cancelar de forma determinista durante el despacho delegado.
/// Las respuestas siguen siendo las grabadas; sólo se controla el ritmo.
struct GatedRecording {
    inner: Arc<RecordedProvider>,
    open: watch::Receiver<bool>,
}

/// Espera la apertura; si el emisor se descarta, sigue adelante y deja que la
/// grabación decida (su primer chequeo de cancelación la detiene).
async fn released(open: &mut watch::Receiver<bool>) {
    loop {
        if *open.borrow_and_update() {
            return;
        }
        if open.changed().await.is_err() {
            return;
        }
    }
}

#[async_trait]
impl ModelProvider for GatedRecording {
    fn info(&self) -> &ProviderInfo {
        self.inner.info()
    }

    async fn review(
        &self,
        input: ReviewInput<'_>,
        cancel: &CancellationToken,
        on_fragment: &mut (dyn for<'fragment> FnMut(&'fragment str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        let mut open = self.open.clone();
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ProviderError::Cancelled),
            () = released(&mut open) => self.inner.review(input, cancel, on_fragment).await,
        }
    }
}

#[tokio::test]
async fn cancelling_during_a_delegated_subtask_never_delivers_a_late_result() {
    let inner = recorded(script());
    let (open, open_rx) = watch::channel(false);
    let provider = Arc::new(GatedRecording {
        inner: Arc::clone(&inner),
        open: open_rx,
    });
    let (service, executor, plan_id) = fixture(provider as Arc<dyn ModelProvider>);
    let mut activity = service.subscribe_activity();
    let mut stream = service.subscribe_stream();

    let started = service
        .start_task("solicitud".into(), task_input(&plan_id))
        .await
        .unwrap();

    // Subtarea 0 en vuelo (planificada y delegada, grabación retenida).
    let mut events = wait_stage(&mut activity, Stage::Delegating).await;
    assert_eq!(
        service.cancel_task(&started.task_id).await.unwrap(),
        AttemptState::Cancelling
    );
    // La puerta se abre DESPUÉS de cancelar: el host ya soltó el futuro en
    // vuelo (el proveedor puede no llegar a observar `cancel`), y si algún
    // futuro sobreviviera, su rama de cancelación gana antes de reproducir.
    // En ningún caso hay una reproducción tardía de la grabación.
    let _ = open.send_replace(true);

    let task = finished(&service, &started.task_id).await;
    let attempt = task.attempts.last().unwrap();
    // Cancelación confirmada, sin resultado tardío ni error de proveedor.
    assert_eq!(attempt.state, AttemptState::Cancelled, "{attempt:?}");
    assert!(
        attempt.result.is_none(),
        "un intento cancelado no lleva resultado"
    );
    assert_eq!(attempt.error_code, None);

    // El árbol de etapas llegó sólo hasta delegar la primera subtarea: sin
    // streaming, validación ni consolidación; nunca hubo `completed`.
    events.extend(drain(&mut activity));
    assert_eq!(
        state_sequence(&events),
        [
            AttemptState::Queued,
            AttemptState::Running,
            AttemptState::Cancelling,
            AttemptState::Cancelled,
        ],
        "{events:?}"
    );
    assert_eq!(
        stage_sequence(&events),
        [
            Some(Stage::PreparingInput),
            Some(Stage::Planning),
            Some(Stage::Delegating),
        ],
        "{events:?}"
    );

    // Ningún fragmento quedó proyectado tras la cancelación.
    assert!(
        stream.try_recv().is_err(),
        "sin resultado tardío en el stream"
    );

    // El plan se consumió (un solo uso) y la grabación quedó intacta: la
    // subtarea cancelada y la consolidación nunca contactaron al proveedor.
    assert!(!executor.contains(&plan_id));
    assert_eq!(inner.unused_steps(), 3);
}

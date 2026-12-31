//! Planificador: cron con recuperación, intervalos, hooks encadenados, sondeos
//! con detección de cambio, topes y pausa. El reloj del planificador lo fija
//! cada test; el de Tokio va pausado para que las esperas no tarden.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use boetos_workflows::{
    Catalog, Engine, EngineLimits, SaveWorkflow, StartRequest, WorkflowOrigin, WorkflowStatus,
    WorkflowStore,
    engine::{
        LlmReply, LlmRequest, McpReply, MemoryRunStore, NodeHost, RunRecord, RunState, RunStore,
        StepState,
        scheduler::{
            FireOutcome, MemorySchedulerStore, Scheduler, SchedulerConfig, SchedulerStore,
            TriggerState,
        },
    },
};
use serde_json::{Value, json};

#[derive(Default)]
struct Host {
    titles: Mutex<Vec<String>>,
    failures: Mutex<std::collections::HashMap<String, u32>>,
    /// Lo que se dijo en voz alta.
    spoken: Mutex<Vec<String>>,
    /// Lo que contesta el servidor MCP de prueba.
    inbox: Mutex<String>,
}

impl Host {
    fn titles(&self) -> Vec<String> {
        self.titles.lock().unwrap().clone()
    }

    fn fail_times(&self, title: &str, times: u32) {
        self.failures.lock().unwrap().insert(title.into(), times);
    }
}

#[async_trait]
impl NodeHost for Host {
    async fn notify(&self, _key: &str, title: &str, _body: &str) -> Result<(), String> {
        let mut failures = self.failures.lock().unwrap();
        if let Some(left) = failures.get_mut(title)
            && *left > 0
        {
            *left -= 1;
            return Err("el sistema rechazó el aviso".into());
        }
        self.titles.lock().unwrap().push(title.to_owned());
        Ok(())
    }

    async fn speak(&self, _key: &str, text: &str) -> Result<(), String> {
        self.spoken.lock().unwrap().push(text.to_owned());
        Ok(())
    }

    async fn show_in_panel(&self, _key: &str, _title: &str, _body: &str) -> Result<(), String> {
        Ok(())
    }

    async fn llm(
        &self,
        _key: &str,
        _request: LlmRequest,
    ) -> Result<LlmReply, boetos_workflows::engine::LlmFailure> {
        Err(boetos_workflows::engine::LlmFailure::NotSent(
            "sin modelo en las pruebas".into(),
        ))
    }

    async fn mcp_call(
        &self,
        _key: &str,
        server: &str,
        tool: &str,
        _arguments: Value,
        read_only: bool,
    ) -> Result<McpReply, String> {
        assert!(read_only && server == "Gmail" && tool == "search_threads");
        Ok(McpReply {
            text: self.inbox.lock().unwrap().clone(),
            is_error: false,
        })
    }
}

struct Harness {
    engine: Engine,
    clock: Arc<std::sync::atomic::AtomicU64>,
    scheduler: Scheduler,
    runs: Arc<MemoryRunStore>,
    cursors: Arc<MemorySchedulerStore>,
    workflows: Arc<dyn WorkflowStore>,
    host: Arc<Host>,
}

/// El bucle del shell: cada run real que termina se le pasa al planificador.
fn forward_finished(engine: &Engine, scheduler: &Scheduler) {
    if let Some(mut finished) = engine.finished() {
        let scheduler = scheduler.clone();
        tokio::spawn(async move {
            while let Some(run) = finished.recv().await {
                let _ = scheduler.announce(&run).await;
            }
        });
    }
}

impl Harness {
    fn new(config: SchedulerConfig) -> Self {
        let runs = Arc::new(MemoryRunStore::new());
        let workflows: Arc<dyn WorkflowStore> =
            Arc::new(boetos_workflows::MemoryWorkflowStore::new());
        let cursors = Arc::new(MemorySchedulerStore::new());
        let host = Arc::new(Host::default());
        let engine = Engine::new(
            Arc::clone(&workflows),
            Arc::clone(&runs) as Arc<dyn RunStore>,
            Arc::clone(&host) as Arc<dyn NodeHost>,
            Catalog::builtin(),
            EngineLimits::default(),
        );
        let clock = Arc::new(std::sync::atomic::AtomicU64::new(1_700_000_000));
        let scheduler = Scheduler::with_clock(
            engine.clone(),
            cursors.clone(),
            config,
            Arc::new({
                let clock = Arc::clone(&clock);
                move || clock.load(std::sync::atomic::Ordering::Relaxed)
            }),
        );
        forward_finished(&engine, &scheduler);
        Self {
            engine,
            scheduler,
            runs,
            cursors,
            workflows,
            host,
            clock,
        }
    }

    /// Guarda un workflow a partir de sus disparadores, nodos y aristas.
    async fn add(&self, id: &str, triggers: Value, nodes: Value, edges: Value) -> String {
        let definition = common::parse(json!({
            "schema": "boetos.workflow/v1", "id": id, "name": id,
            "triggers": triggers, "nodes": nodes, "edges": edges,
        }));
        self.workflows
            .save(SaveWorkflow {
                definition,
                author: WorkflowOrigin::User,
                now: 1,
            })
            .await
            .expect("se guarda");
        id.to_owned()
    }

    async fn approve(&self, id: &str) {
        self.workflows
            .set_status(id, WorkflowStatus::Approved, 2)
            .await
            .unwrap();
    }

    async fn activate(&self, id: &str) {
        self.approve(id).await;
        self.scheduler
            .set_status(id, WorkflowStatus::Active, 3)
            .await
            .unwrap();
    }

    /// Un tick y, hasta que todo lo que disparó termine, esperas cortas.
    async fn tick(&self, now: u64) {
        self.scheduler
            .tick(now, false)
            .await
            .expect("almacén en memoria");
        self.settle().await;
    }

    async fn settle(&self) {
        tokio::time::timeout(Duration::from_secs(3_600), async {
            // «En reposo» tres veces seguidas: entre un run y su hook hay un
            // instante en que no hay nada reservado.
            let mut quiet = 0;
            while quiet < 3 {
                if self.scheduler.idle() {
                    quiet += 1;
                } else {
                    quiet = 0;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("el planificador queda en reposo");
    }

    async fn runs_of(&self, id: &str) -> Vec<RunRecord> {
        self.runs.list_runs(id, 50).await.unwrap()
    }

    async fn cursor(&self, id: &str, trigger: &str) -> Option<TriggerState> {
        SchedulerStore::load_trigger(self.cursors.as_ref(), id, trigger)
            .await
            .unwrap()
    }
}

fn notify(id: &str, title: &str) -> Value {
    json!({"id": id, "type": "notify.toast", "params": {"title": title, "body": "x"}})
}

/// Las 9:00 de un día fijo, en la hora local de la máquina (el cron es local).
fn nine_am() -> u64 {
    use chrono::TimeZone;
    chrono::Local
        .with_ymd_and_hms(2026, 12, 21, 9, 0, 0)
        .unwrap()
        .timestamp()
        .try_into()
        .unwrap()
}

const MINUTE: u64 = 60;
const HOUR: u64 = 3_600;

async fn daily(catchup: &str) -> Harness {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "diario",
        json!([{"id": "cada_dia", "type": "trigger.schedule",
            "params": {"cron": "0 9 * * *", "catchup": catchup}}]),
        json!([notify("aviso", "buen día")]),
        json!([]),
    )
    .await;
    h.activate("diario").await;
    h
}

#[tokio::test(start_paused = true)]
async fn a_schedule_fires_once_at_its_time_even_if_the_tick_arrives_late() {
    let h = daily("skip").await;
    let nine = nine_am();
    h.tick(nine - HOUR).await;
    assert!(h.runs_of("diario").await.is_empty());
    assert_eq!(
        h.cursor("diario", "cada_dia").await.unwrap().next_fire_at,
        Some(nine)
    );

    // Ticks normales (menos de un minuto entre uno y otro); el de la hora
    // pasa 7 s tarde, porque el host llama cada 30 s: cuenta igual.
    h.tick(nine - 30).await;
    h.tick(nine + 7).await;
    let runs = h.runs_of("diario").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger["scheduled_at"], json!(nine));
    assert_eq!(runs[0].trigger["kind"], json!("schedule"));
    assert_eq!(h.host.titles(), ["buen día"]);
    // Y el próximo vencimiento es mañana a las 9.
    assert_eq!(
        h.cursor("diario", "cada_dia").await.unwrap().next_fire_at,
        Some(nine + 24 * HOUR)
    );
}

#[tokio::test(start_paused = true)]
async fn after_a_long_sleep_catchup_decides_what_happens_with_the_missed_fires() {
    // Un cron horario y poco más de tres horas de suspensión: cuatro disparos perdidos.
    // El tick de la vuelta llega 17 s después de la hora en punto.
    let base = nine_am();
    let back = base + 3 * HOUR + 17;
    let skipped = Harness::new(SchedulerConfig::default());
    skipped
        .add(
            "horario",
            json!([{"id": "h", "type": "trigger.schedule",
        "params": {"cron": "0 * * * *", "catchup": "skip"}}]),
            json!([notify("n", "salto")]),
            json!([]),
        )
        .await;
    skipped.activate("horario").await;
    skipped.tick(base - 30).await;
    skipped.tick(back).await;
    assert_eq!(
        skipped.runs_of("horario").await.len(),
        0,
        "skip descarta lo perdido"
    );

    let once = Harness::new(SchedulerConfig::default());
    once.add(
        "horario",
        json!([{"id": "h", "type": "trigger.schedule",
        "params": {"cron": "0 * * * *", "catchup": "once"}}]),
        json!([notify("n", "una vez")]),
        json!([]),
    )
    .await;
    once.activate("horario").await;
    once.tick(base - 30).await;
    once.tick(back).await;
    assert_eq!(
        once.runs_of("horario").await.len(),
        1,
        "once corre una sola vez"
    );

    let all = Harness::new(SchedulerConfig::default());
    all.add(
        "horario",
        json!([{"id": "h", "type": "trigger.schedule",
        "params": {"cron": "0 * * * *", "catchup": "all"}}]),
        json!([notify("n", "todo")]),
        json!([]),
    )
    .await;
    all.activate("horario").await;
    all.tick(base - 30).await;
    all.tick(back).await;
    let runs = all.runs_of("horario").await;
    assert_eq!(runs.len(), 4, "all recupera cada hora perdida, en orden");
    assert_eq!(
        scheduled(&runs),
        vec![base, base + HOUR, base + 2 * HOUR, base + 3 * HOUR]
    );
    assert_eq!(
        all.cursor("horario", "h").await.unwrap().next_fire_at,
        Some(base + 4 * HOUR)
    );
}

/// El run más reciente (list_runs devuelve los más nuevos primero).
fn latest(runs: &[RunRecord]) -> &RunRecord {
    &runs[0]
}

/// Las fechas programadas de los runs, ordenadas.
fn scheduled(runs: &[RunRecord]) -> Vec<u64> {
    let mut times: Vec<u64> = runs
        .iter()
        .map(|run| run.trigger["scheduled_at"].as_u64().unwrap())
        .collect();
    times.sort_unstable();
    times
}

#[tokio::test(start_paused = true)]
async fn an_interval_waits_one_period_and_then_counts_from_the_last_run() {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "cada_minuto",
        json!([{"id": "i", "type": "trigger.interval", "params": {"every": "1m"}}]),
        json!([notify("n", "tata")]),
        json!([]),
    )
    .await;
    h.activate("cada_minuto").await;
    let start = nine_am();
    h.tick(start).await;
    assert!(
        h.runs_of("cada_minuto").await.is_empty(),
        "el primer período se espera"
    );
    assert_eq!(
        h.cursor("cada_minuto", "i").await.unwrap().next_fire_at,
        Some(start + MINUTE)
    );
    h.tick(start + MINUTE).await;
    assert_eq!(h.runs_of("cada_minuto").await.len(), 1);
    // Tras una hora apagado vuelve a disparar una sola vez, no sesenta.
    h.tick(start + HOUR).await;
    assert_eq!(h.runs_of("cada_minuto").await.len(), 2);
}

/// Consume el único cupo horario con un hook a `at` (segundos Unix).
async fn occupy_hourly_slot(h: &Harness, at: u64) {
    h.add(
        "cupo",
        json!([{"id": "h", "type": "trigger.hook", "params": {"event": "app_started"}}]),
        json!([notify("n", "cupo")]),
        json!([]),
    )
    .await;
    h.activate("cupo").await;
    h.clock.store(at, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "", &[])
            .await
            .unwrap(),
        1
    );
    h.settle().await;
}

#[tokio::test(start_paused = true)]
async fn a_cron_retries_its_pending_occurrence_when_the_hourly_cap_frees_up() {
    let h = Harness::new(SchedulerConfig {
        runs_per_hour: 1,
        ..SchedulerConfig::default()
    });
    let due = nine_am();
    occupy_hourly_slot(&h, due - HOUR + 10).await;
    h.add(
        "diario",
        json!([{"id": "t", "type": "trigger.schedule", "params": {"cron": "0 9 * * *", "catchup": "skip"}}]),
        json!([notify("n", "diario")]),
        json!([]),
    ).await;
    h.activate("diario").await;
    h.tick(due - 30).await;
    h.tick(due).await;
    let pending = h.cursor("diario", "t").await.unwrap();
    assert_eq!(pending.pending_at, Some(due));
    assert_eq!(pending.pending_reason.as_deref(), Some("hour_limit"));
    assert!(h.runs_of("diario").await.is_empty());

    h.tick(due + 10).await;
    h.tick(due + 20).await;
    assert_eq!(scheduled(&h.runs_of("diario").await), [due]);
    assert_eq!(h.cursor("diario", "t").await.unwrap().pending_at, None);
}

#[tokio::test(start_paused = true)]
async fn an_interval_reports_the_expired_occurrence_and_keeps_only_the_next_one() {
    let mut h = Harness::new(SchedulerConfig {
        runs_per_hour: 1,
        ..SchedulerConfig::default()
    });
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    h.scheduler = h
        .scheduler
        .clone()
        .on_schedule_missed(move |name, at, reason| {
            seen.lock()
                .unwrap()
                .push((name.to_owned(), at, reason.to_owned()));
        });
    let start = nine_am();
    occupy_hourly_slot(&h, start).await;
    h.add(
        "intervalo",
        json!([{"id": "i", "type": "trigger.interval", "params": {"every": "1m"}}]),
        json!([notify("n", "intervalo")]),
        json!([]),
    )
    .await;
    h.activate("intervalo").await;
    h.tick(start).await;
    h.tick(start + MINUTE).await;
    h.tick(start + 2 * MINUTE).await;
    h.tick(start + 2 * MINUTE + 10).await;
    let cursor = h.cursor("intervalo", "i").await.unwrap();
    assert_eq!(cursor.last_skip_at, Some(start + MINUTE));
    assert_eq!(cursor.pending_at, Some(start + 2 * MINUTE));
    assert_eq!(
        log.lock().unwrap().as_slice(),
        &[("intervalo · i".into(), start + MINUTE, "hour_limit".into())]
    );
    assert!(h.runs_of("intervalo").await.is_empty());
}

/// El caso del correo: la sonda lee un contador del estado y solo avisa si cambió.
async fn mail(h: &Harness, detect: Value) {
    h.add(
        "correo",
        json!([{"id": "sondeo", "type": "trigger.poll",
            "params": {"every": "1m", "probe": "medir", "detect": detect}}]),
        json!([
            {"id": "medir", "type": "state.get", "params": {"key": "n", "default": 0}},
            notify("avisar", "tenés {{ nodes.medir.output }} sin leer")
        ]),
        json!([{"from": "medir", "to": "avisar"}]),
    )
    .await;
    h.activate("correo").await;
}

fn changed() -> Value {
    json!({"strategy": "changed", "key": "nodes.medir.output"})
}

#[tokio::test(start_paused = true)]
async fn a_poll_primes_on_activation_fires_on_change_and_stays_quiet_otherwise() {
    let h = Harness::new(SchedulerConfig::default());
    mail(&h, changed()).await;
    let start = nine_am();

    // Al activar mide enseguida y solo guarda el valor: no hay run ni aviso.
    h.tick(start).await;
    assert!(h.runs_of("correo").await.is_empty(), "cebar no dispara");
    assert!(h.host.titles().is_empty());
    let cursor = h.cursor("correo", "sondeo").await.unwrap();
    assert_eq!(cursor.measurements, 1);
    assert_eq!(cursor.poll.previous, Some(json!(0)));

    // Sin cambio: otra medición, nada más.
    h.tick(start + MINUTE).await;
    assert_eq!(h.cursor("correo", "sondeo").await.unwrap().measurements, 2);
    assert!(h.runs_of("correo").await.is_empty());

    // Cambia el contador: un run, y el run ve lo medido por la sonda.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(8), 0)
        .await
        .unwrap();
    h.tick(start + 2 * MINUTE).await;
    let runs = h.runs_of("correo").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger["kind"], json!("poll"));
    assert_eq!(runs[0].trigger["previous"], json!(0));
    assert_eq!(runs[0].trigger["value"], json!(8));
    assert_eq!(
        h.host.titles(),
        ["tenés 8 sin leer"],
        "el aviso lee la medición, no vuelve a medir"
    );
    let steps = h.runs.steps(&runs[0].id).await.unwrap();
    assert!(
        steps
            .iter()
            .any(|step| step.node_id == "medir" && step.state == StepState::Reused)
    );
    assert_eq!(
        h.cursor("correo", "sondeo").await.unwrap().poll.previous,
        Some(json!(8))
    );

    // El nuevo valor ya es el normal: no vuelve a avisar.
    h.tick(start + 3 * MINUTE).await;
    assert_eq!(h.runs_of("correo").await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_change_is_not_committed_until_its_run_succeeds() {
    let h = Harness::new(SchedulerConfig::default());
    mail(&h, changed()).await;
    let start = nine_am();
    h.tick(start).await;
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(5), 0)
        .await
        .unwrap();
    // El aviso falla una vez: el run falla y el cambio queda pendiente.
    h.host.fail_times("tenés 5 sin leer", 1);
    h.tick(start + MINUTE).await;
    assert_eq!(h.runs_of("correo").await.len(), 1);
    assert_eq!(h.runs_of("correo").await[0].state, RunState::Failed);
    assert_eq!(
        h.cursor("correo", "sondeo").await.unwrap().poll.previous,
        Some(json!(0))
    );

    // La medición siguiente vuelve a detectarlo, y ahora termina bien.
    h.tick(start + 2 * MINUTE).await;
    let runs = h.runs_of("correo").await;
    assert_eq!(runs.len(), 2);
    assert_eq!(latest(&runs).state, RunState::Completed);
    assert_eq!(
        h.cursor("correo", "sondeo").await.unwrap().poll.previous,
        Some(json!(5))
    );
    h.tick(start + 3 * MINUTE).await;
    assert_eq!(h.runs_of("correo").await.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_change_that_reverts_before_holding_long_enough_never_fires() {
    let h = Harness::new(SchedulerConfig::default());
    mail(
        &h,
        json!({"strategy": "changed", "key": "nodes.medir.output", "for": "2m"}),
    )
    .await;
    let start = nine_am();
    h.tick(start).await;
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(3), 0)
        .await
        .unwrap();
    h.tick(start + MINUTE).await;
    assert_eq!(
        h.cursor("correo", "sondeo")
            .await
            .unwrap()
            .poll
            .pending
            .as_ref()
            .map(|pending| pending.since),
        Some(start + MINUTE)
    );
    // Vuelve al valor anterior antes de los 2 minutos: se descarta.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(0), 0)
        .await
        .unwrap();
    h.tick(start + 2 * MINUTE).await;
    assert!(
        h.cursor("correo", "sondeo")
            .await
            .unwrap()
            .poll
            .pending
            .is_none()
    );
    h.tick(start + 3 * MINUTE).await;
    assert!(h.runs_of("correo").await.is_empty());

    // Un cambio que se sostiene sí dispara, con `trigger.value` ya asentado.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(9), 0)
        .await
        .unwrap();
    h.tick(start + 4 * MINUTE).await;
    assert!(h.runs_of("correo").await.is_empty());
    h.tick(start + 5 * MINUTE).await;
    assert!(h.runs_of("correo").await.is_empty());
    h.tick(start + 6 * MINUTE).await;
    assert_eq!(h.host.titles(), ["tenés 9 sin leer"]);
}

#[tokio::test(start_paused = true)]
async fn only_new_ids_fire_and_an_id_evicted_from_the_history_counts_as_new() {
    let h = Harness::new(SchedulerConfig::default());
    mail(
        &h,
        json!({"strategy": "unique", "key": "nodes.medir.output", "history": 2}),
    )
    .await;
    let start = nine_am();
    // La bandeja de siempre está antes de activar: el cebado la recuerda.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(["a", "b"]), 0)
        .await
        .unwrap();
    h.tick(start).await;
    assert!(
        h.runs_of("correo").await.is_empty(),
        "cebar con la bandeja inicial"
    );

    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(["a", "b", "c"]), 0)
        .await
        .unwrap();
    h.tick(start + MINUTE).await;
    let runs = h.runs_of("correo").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger["value"], json!(["c"]), "solo lo no visto");

    // El historial guarda 2 ids (quedan b y c): solo «d» es nuevo.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(["b", "c", "d"]), 0)
        .await
        .unwrap();
    h.tick(start + 2 * MINUTE).await;
    let runs = h.runs_of("correo").await;
    assert_eq!(runs.len(), 2);
    assert_eq!(latest(&runs).trigger["value"], json!(["d"]));

    // Sin novedades (el historial quedó con c y d) no dispara.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(["c", "d"]), 0)
        .await
        .unwrap();
    h.tick(start + 3 * MINUTE).await;
    assert_eq!(h.runs_of("correo").await.len(), 2);

    // «a» salió del historial hace dos fires: si vuelve, cuenta como nuevo.
    RunStore::state_set(h.runs.as_ref(), "correo", "n", &json!(["c", "d", "a"]), 0)
        .await
        .unwrap();
    h.tick(start + 4 * MINUTE).await;
    let runs = h.runs_of("correo").await;
    assert_eq!(runs.len(), 3);
    assert_eq!(latest(&runs).trigger["value"], json!(["a"]));
}

#[tokio::test(start_paused = true)]
async fn a_failed_probe_leaves_a_trace_in_the_cursor_and_no_run() {
    let h = Harness::new(SchedulerConfig::default());
    // La clave lee un campo que la sonda no tiene: la medición no puede evaluarse.
    mail(
        &h,
        json!({"strategy": "changed", "key": "nodes.medir.output.inexistente"}),
    )
    .await;
    let start = nine_am();
    h.tick(start).await;
    let cursor = h.cursor("correo", "sondeo").await.unwrap();
    assert!(
        cursor.last_error.is_some(),
        "la persona tiene que poder ver por qué no dispara"
    );
    assert_eq!(cursor.measurements, 0);
    assert!(h.runs_of("correo").await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_finished_workflow_fires_its_hooks_and_a_chain_does_not_loop() {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "a",
        json!([{"id": "m", "type": "trigger.manual", "params": {}}]),
        json!([notify("n", "A")]),
        json!([]),
    )
    .await;
    h.add(
        "b",
        json!([{"id": "al_terminar", "type": "trigger.hook",
        "params": {"event": "workflow_finished", "workflow": "a"}}]),
        json!([notify("n", "B")]),
        json!([]),
    )
    .await;
    // Un ciclo: X observa a Y e Y observa a X.
    h.add("x", json!([{"id": "m", "type": "trigger.manual", "params": {}},
        {"id": "h", "type": "trigger.hook", "params": {"event": "workflow_finished", "workflow": "y"}}]),
        json!([notify("n", "X")]), json!([])).await;
    h.add("y", json!([{"id": "h", "type": "trigger.hook", "params": {"event": "workflow_finished", "workflow": "x"}}]),
        json!([notify("n", "Y")]), json!([])).await;
    for id in ["a", "b", "x", "y"] {
        h.activate(id).await;
    }

    h.engine
        .run_to_end(StartRequest {
            workflow_id: "a".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.host.titles(), ["A", "B"]);
    assert_eq!(
        h.runs_of("b").await[0].trigger["event"],
        json!("workflow_finished")
    );
    assert_eq!(h.runs_of("b").await[0].trigger["source"], json!("a"));

    h.engine
        .run_to_end(StartRequest {
            workflow_id: "x".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.runs_of("y").await.len(), 1, "X terminó y disparó a Y");
    assert_eq!(
        h.runs_of("x").await.len(),
        1,
        "Y terminó, pero X ya está en la cadena"
    );

    // Un dry run no tiene efectos y no encadena nada.
    let before = h.runs_of("b").await.len();
    h.engine
        .run_to_end(StartRequest {
            workflow_id: "a".into(),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.runs_of("b").await.len(), before);
}

#[tokio::test(start_paused = true)]
async fn a_failed_workflow_fires_workflow_failed_hooks_with_the_error() {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "roto",
        json!([{"id": "m", "type": "trigger.manual", "params": {}}]),
        json!([{"id": "n", "type": "notify.toast", "params": {"title": "nunca", "body": "x"}}]),
        json!([]),
    )
    .await;
    h.add("vigia", json!([{"id": "h", "type": "trigger.hook",
        "params": {"event": "workflow_failed", "workflow": "roto"}}]),
        json!([{"id": "dice", "type": "notify.toast", "params": {"title": "falló: {{ trigger.detail }}", "body": "x"}}]),
        json!([])).await;
    h.activate("roto").await;
    h.activate("vigia").await;
    h.host.fail_times("nunca", 99);
    h.engine
        .run_to_end(StartRequest {
            workflow_id: "roto".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    h.settle().await;
    let titles = h.host.titles();
    assert_eq!(titles.len(), 1);
    assert!(
        titles[0].starts_with("falló: «n»: el sistema rechazó"),
        "{titles:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn app_events_reach_hooks_and_honor_the_hourly_cap_and_the_pause() {
    let h = Harness::new(SchedulerConfig {
        runs_per_hour: 1,
        ..SchedulerConfig::default()
    });
    for id in ["uno", "dos"] {
        h.add(
            id,
            json!([{"id": "h", "type": "trigger.hook", "params": {"event": "app_started"}}]),
            json!([notify("n", id)]),
            json!([]),
        )
        .await;
        h.activate(id).await;
    }
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "arrancó", &[])
            .await
            .unwrap(),
        1
    );
    h.settle().await;
    assert_eq!(h.host.titles().len(), 1, "tope de un disparo por hora");

    // El interruptor global se guarda y bloquea hooks.
    h.scheduler
        .configure(SchedulerConfig {
            paused: true,
            runs_per_hour: 1,
            simultaneous: 4,
        })
        .await
        .unwrap();
    assert!(h.cursors.config().await.unwrap().paused);
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "otra vez", &[])
            .await
            .unwrap(),
        0
    );

    h.scheduler.set_paused(false).await.unwrap();
    assert!(!h.cursors.config().await.unwrap().paused);
    // Despausado, pero el único turno de esta hora ya se usó.
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "otra vez", &[])
            .await
            .unwrap(),
        0
    );
    // Una hora después, el tope se libera.
    h.clock
        .fetch_add(HOUR, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "más", &[])
            .await
            .unwrap(),
        1
    );
    h.settle().await;
    assert_eq!(h.host.titles().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn only_active_workflows_are_dispatched_and_activation_resets_the_cursor() {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "mail",
        json!([{"id": "i", "type": "trigger.interval", "params": {"every": "1m"}}]),
        json!([notify("n", "tata")]),
        json!([]),
    )
    .await;
    let start = nine_am();
    // Borrador: ni se agenda.
    h.tick(start).await;
    assert!(h.cursor("mail", "i").await.is_none());
    // Aprobado pero no activo: tampoco.
    h.approve("mail").await;
    h.tick(start + MINUTE).await;
    assert!(h.cursor("mail", "i").await.is_none());
    assert!(h.runs_of("mail").await.is_empty());

    // Ya estaba aprobado: se activa y el cursor arranca de cero.
    h.scheduler
        .set_status("mail", WorkflowStatus::Active, 4)
        .await
        .unwrap();
    h.tick(start + 2 * MINUTE).await;
    assert!(h.cursor("mail", "i").await.is_some());
    // Pausado por fuera del planificador: el tick lo deja de agendar.
    h.workflows
        .set_status("mail", WorkflowStatus::Paused, 9)
        .await
        .unwrap();
    h.tick(start + 3 * MINUTE).await;
    let before = h.cursor("mail", "i").await.unwrap().next_fire_at;
    // Reactivar reinicia el cursor (vuelve a esperar un período).
    h.scheduler
        .set_status("mail", WorkflowStatus::Active, 10)
        .await
        .unwrap();
    assert!(
        h.cursor("mail", "i").await.is_none(),
        "cursor anterior: {before:?}"
    );
    h.tick(start + 4 * MINUTE).await;
    assert!(h.runs_of("mail").await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_edited_version_discards_the_old_cursor_and_its_fires() {
    let h = Harness::new(SchedulerConfig::default());
    h.add(
        "v",
        json!([{"id": "i", "type": "trigger.interval", "params": {"every": "1m"}}]),
        json!([notify("n", "v1")]),
        json!([]),
    )
    .await;
    h.activate("v").await;
    let start = nine_am();
    h.tick(start).await;
    assert_eq!(h.cursor("v", "i").await.unwrap().version, 1);
    // Se edita (vuelve a borrador) mientras el disparo está por vencer.
    h.add(
        "v",
        json!([{"id": "i", "type": "trigger.interval", "params": {"every": "1m"}}]),
        json!([notify("n", "v2")]),
        json!([]),
    )
    .await;
    h.tick(start + MINUTE).await;
    assert!(h.runs_of("v").await.is_empty(), "un borrador no se dispara");
    // Al reactivar la versión nueva se empieza de cero.
    h.activate("v").await;
    assert!(
        h.cursor("v", "i").await.is_none(),
        "el cursor era de la versión anterior"
    );
    h.tick(start + 2 * MINUTE).await;
    assert!(h.runs_of("v").await.is_empty());
    assert_eq!(h.cursor("v", "i").await.unwrap().version, 2);
}

/// Respuesta de `search_threads` con un hilo por correo; `id` distingue su fecha.
fn inbox(ids: &[&str]) -> String {
    let threads: Vec<_> = ids
        .iter()
        .map(|id| {
            json!({"id": format!("h{id}"), "messages": [
                {"id": id, "date": format!("2026-03-01T09:00:00.{id}Z")}
            ]})
        })
        .collect();
    json!({"threads": threads}).to_string()
}

/// La plantilla «correo nuevo → aviso» contra un Gmail de prueba: avisa una vez por cada
/// tanda de correos no vistos, por notificación y por voz.
#[tokio::test(start_paused = true)]
async fn the_new_mail_template_announces_only_unseen_messages() {
    let h = Harness::new(SchedulerConfig::default());
    let template = boetos_workflows::templates::templates()
        .into_iter()
        .find(|t| t.id == "correo_nuevo_aviso")
        .expect("la plantilla existe");
    h.workflows
        .save(SaveWorkflow {
            definition: template,
            author: WorkflowOrigin::User,
            now: 1,
        })
        .await
        .expect("se guarda");
    *h.host.inbox.lock().unwrap() = inbox(&[]);
    h.activate("correo_nuevo_aviso").await;
    let start = nine_am();
    let mut said: Vec<&str> = Vec::new();
    for (round, (mail, expected)) in [
        (vec![], None), // ceba, aunque la bandeja esté vacía
        (vec!["a1"], Some("Correos nuevos: 1.")),
        (vec!["a1"], None),
        (vec!["c3", "b2", "a1"], Some("Correos nuevos: 2.")),
        (vec!["c3"], None),       // borró dos
        (vec!["c3", "b2"], None), // recuperó uno que ya había visto
    ]
    .into_iter()
    .enumerate()
    {
        *h.host.inbox.lock().unwrap() = inbox(&mail);
        h.tick(start + round as u64 * 30 * MINUTE).await;
        said.extend(expected);
        assert_eq!(*h.host.spoken.lock().unwrap(), said, "ronda {round}");
        assert_eq!(h.host.titles().len(), said.len(), "ronda {round}");
    }
}

async fn save_definition(h: &Harness, definition: Value) {
    h.workflows
        .save(SaveWorkflow {
            definition: common::parse(definition),
            author: WorkflowOrigin::User,
            now: 1,
        })
        .await
        .expect("se guarda");
}

#[tokio::test(start_paused = true)]
async fn a_webhook_fires_with_its_validated_body_as_inputs() {
    let h = Harness::new(SchedulerConfig::default());
    save_definition(
        &h,
        json!({
            "schema": "boetos.workflow/v1", "id": "gancho", "name": "Gancho",
            "inputs": {"type": "object", "properties": {"n": {"type": "number"}}, "required": ["n"]},
            "triggers": [{"id": "entrada", "type": "trigger.webhook", "params": {}}],
            "nodes": [notify("avisar", "llegó")],
            "edges": []
        }),
    )
    .await;
    h.activate("gancho").await;

    // Sin el campo obligatorio: rechazado sin run.
    let outcome = h
        .scheduler
        .webhook("gancho", "entrada", json!({}))
        .await
        .unwrap();
    assert!(matches!(outcome, FireOutcome::Invalid(_)), "{outcome:?}");
    assert!(h.runs_of("gancho").await.is_empty());

    // Disparador que no existe: NotFound.
    let outcome = h
        .scheduler
        .webhook("gancho", "otro", json!({"n": 1}))
        .await
        .unwrap();
    assert_eq!(outcome, FireOutcome::NotFound);

    // Cuerpo válido: un run con las entradas puestas.
    let outcome = h
        .scheduler
        .webhook("gancho", "entrada", json!({"n": 5}))
        .await
        .unwrap();
    assert_eq!(outcome, FireOutcome::Fired);
    h.settle().await;
    let runs = h.runs_of("gancho").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, RunState::Completed);
    assert_eq!(runs[0].trigger["kind"], json!("webhook"));
    assert_eq!(runs[0].trigger["body"]["n"], json!(5));
    assert_eq!(runs[0].inputs["n"], json!(5));
    assert_eq!(h.host.titles(), ["llegó"]);
}

#[tokio::test(start_paused = true)]
async fn a_webhook_on_an_inactive_workflow_is_skipped() {
    let h = Harness::new(SchedulerConfig::default());
    save_definition(
        &h,
        json!({
            "schema": "boetos.workflow/v1", "id": "dormido", "name": "Dormido",
            "triggers": [{"id": "entrada", "type": "trigger.webhook", "params": {}}],
            "nodes": [notify("avisar", "llegó")],
            "edges": []
        }),
    )
    .await;
    let outcome = h
        .scheduler
        .webhook("dormido", "entrada", json!({}))
        .await
        .unwrap();
    assert_eq!(outcome, FireOutcome::Skipped);
    assert!(h.runs_of("dormido").await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_file_watch_event_fires_and_its_spec_is_listed_for_the_watcher() {
    let h = Harness::new(SchedulerConfig::default());
    save_definition(
        &h,
        json!({
            "schema": "boetos.workflow/v1", "id": "vigia", "name": "Vigía",
            "permissions": {"fs": {"read": ["C:/vigilada"], "write": []}},
            "triggers": [{
                "id": "carpeta", "type": "trigger.file_watch",
                "params": {"path": "C:/vigilada", "glob": "*.txt", "events": ["created"], "debounce_secs": 1}
            }],
            "nodes": [notify("avisar", "cambió")],
            "edges": []
        }),
    )
    .await;
    h.activate("vigia").await;

    let specs = h.scheduler.watch_triggers().await.unwrap();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].workflow_id, "vigia");
    assert_eq!(specs[0].trigger_id, "carpeta");
    assert_eq!(specs[0].path, "C:/vigilada");
    assert_eq!(specs[0].glob.as_deref(), Some("*.txt"));
    assert_eq!(specs[0].events, ["created"]);
    assert_eq!(specs[0].debounce_secs, 1);

    let outcome = h
        .scheduler
        .file_watch("vigia", "carpeta", "created", "C:/vigilada/nota.txt")
        .await
        .unwrap();
    assert_eq!(outcome, FireOutcome::Fired);
    h.settle().await;
    let runs = h.runs_of("vigia").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].trigger["kind"], json!("file_watch"));
    assert_eq!(runs[0].trigger["event"], json!("created"));
    assert_eq!(runs[0].trigger["path"], json!("C:/vigilada/nota.txt"));

    let outcome = h
        .scheduler
        .file_watch("vigia", "otro", "created", "C:/vigilada/nota.txt")
        .await
        .unwrap();
    assert_eq!(outcome, FireOutcome::NotFound);
}

/// Un evento bloqueado por tope se puede retener; uno de un workflow pausado ya no corresponde.
#[tokio::test(start_paused = true)]
async fn a_file_watch_distinguishes_capacity_from_an_inactive_workflow() {
    let h = Harness::new(SchedulerConfig {
        runs_per_hour: 1,
        ..SchedulerConfig::default()
    });
    save_definition(&h, json!({
        "schema": "boetos.workflow/v1", "id": "vigia", "name": "Vigía",
        "permissions": {"fs": {"read": ["C:/vigilada"], "write": []}},
        "triggers": [{"id": "carpeta", "type": "trigger.file_watch", "params": {"path": "C:/vigilada"}}],
        "nodes": [notify("avisar", "cambió")], "edges": []
    })).await;
    h.activate("vigia").await;
    let spec = h.scheduler.watch_triggers().await.unwrap().remove(0);
    assert_eq!(
        h.scheduler
            .file_watch_for(&spec, "created", "C:/vigilada/primero.txt")
            .await
            .unwrap(),
        FireOutcome::Fired
    );
    h.settle().await;
    let without_capacity = h
        .scheduler
        .file_watch_for(&spec, "created", "C:/vigilada/otro.txt")
        .await
        .unwrap();
    h.scheduler.set_paused(true).await.unwrap();
    assert_eq!(
        h.scheduler
            .file_watch_for(&spec, "created", "C:/vigilada/otro.txt")
            .await
            .unwrap(),
        FireOutcome::Paused
    );
    h.scheduler.set_paused(false).await.unwrap();
    h.scheduler
        .set_status("vigia", WorkflowStatus::Paused, 4)
        .await
        .unwrap();
    let inactive = h
        .scheduler
        .file_watch_for(&spec, "created", "C:/vigilada/otro.txt")
        .await
        .unwrap();
    assert_eq!(without_capacity, FireOutcome::AtCapacity);
    assert_eq!(inactive, FireOutcome::Skipped);
    assert_eq!(h.runs_of("vigia").await.len(), 1);
}

/// Aunque sobre cupo global, `single` rechaza una segunda admisión hasta que termine la primera.
#[tokio::test]
async fn a_file_watch_reports_workflow_concurrency_before_claiming_it_fired() {
    let h = Harness::new(SchedulerConfig::default());
    save_definition(&h, json!({
        "schema": "boetos.workflow/v1", "id": "vigia", "name": "Vigía",
        "permissions": {"fs": {"read": ["C:/vigilada"], "write": []}},
        "triggers": [{"id": "carpeta", "type": "trigger.file_watch", "params": {"path": "C:/vigilada"}}],
        "nodes": [{"id": "espera", "type": "flow.wait_for_event", "params": {"event":"run_completed", "timeout":"1m"}}],
        "edges": []
    })).await;
    h.activate("vigia").await;
    let (event, a, b) = ("created", "C:/vigilada/a.txt", "C:/vigilada/b.txt");
    assert_eq!(
        h.scheduler
            .file_watch("vigia", "carpeta", event, a)
            .await
            .unwrap(),
        FireOutcome::Fired
    );
    assert_eq!(
        h.scheduler
            .file_watch("vigia", "carpeta", event, b)
            .await
            .unwrap(),
        FireOutcome::AtCapacity
    );
    let runs = h.runs_of("vigia").await;
    assert_eq!(runs.len(), 1);
    assert!(h.engine.cancel(&runs[0].id).await);
    h.settle().await;
    assert_eq!(
        h.scheduler
            .file_watch("vigia", "carpeta", event, b)
            .await
            .unwrap(),
        FireOutcome::Fired
    );
    let runs = h.runs_of("vigia").await;
    assert_eq!(runs.len(), 2);
    assert!(h.engine.cancel(&runs[0].id).await);
    h.settle().await;
}

#[tokio::test]
async fn a_run_waiting_for_the_person_does_not_use_a_simultaneous_slot() {
    let h = Harness::new(SchedulerConfig {
        simultaneous: 1,
        ..SchedulerConfig::default()
    });
    let hook = json!([{"id": "h", "type": "trigger.hook", "params": {"event": "app_started"}}]);
    h.add(
        "pregunta",
        hook,
        json!([{"id": "p", "type": "human.approve", "params": {"title": "¿Sigo?"}}]),
        json!([]),
    )
    .await;
    h.activate("pregunta").await;
    assert_eq!(
        h.scheduler
            .hook("app_started", None, "", &[])
            .await
            .unwrap(),
        1
    );
    h.settle().await;
    assert_eq!(
        h.runs_of("pregunta").await[0].state,
        RunState::WaitingForHuman
    );

    h.add(
        "otro",
        json!([{"id": "h", "type": "trigger.hook", "params": {"event": "app_started"}}]),
        json!([notify("n", "corrí igual")]),
        json!([]),
    )
    .await;
    h.activate("otro").await;
    h.scheduler
        .hook("app_started", None, "", &[])
        .await
        .unwrap();
    h.settle().await;
    assert!(h.host.titles().contains(&"corrí igual".to_owned()));

    // Cancelar el que espera devuelve el cupo justo: ni queda tomado ni sobra uno.
    let waiting = h.runs_of("pregunta").await;
    for run in waiting {
        assert!(h.engine.cancel(&run.id).await || run.state != RunState::WaitingForHuman);
    }
    h.settle().await;
    h.scheduler
        .configure(SchedulerConfig {
            simultaneous: 1,
            ..SchedulerConfig::default()
        })
        .await
        .unwrap();
    h.add(
        "lento",
        json!([{"id": "h", "type": "trigger.hook", "params": {"event": "run_failed"}}]),
        json!([{"id": "d", "type": "flow.wait_for_event", "params": {"event": "run_completed", "timeout": "1m"}}]),
        json!([]),
    )
    .await;
    h.activate("lento").await;
    h.scheduler.hook("run_failed", None, "", &[]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.runs_of("lento").await[0].state, RunState::Running);
    assert!(!h.scheduler.idle(), "el que corre cuenta");
    let before = h.host.titles().len();
    h.scheduler
        .hook("app_started", None, "", &[])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.host.titles().len(), before, "no hay un segundo lugar");
}

#[tokio::test]
async fn closing_interrupts_what_runs_and_keeps_what_waits_for_the_person() {
    let h = Harness::new(SchedulerConfig::default());
    let manual = json!([{"id": "m", "type": "trigger.manual", "params": {}}]);
    for (id, node) in [
        (
            "lento",
            json!({"id": "d", "type": "flow.wait_for_event", "params": {"event": "run_completed", "timeout": "1m"}}),
        ),
        (
            "pregunta",
            json!({"id": "p", "type": "human.approve", "params": {"title": "¿Sigo?"}}),
        ),
    ] {
        h.add(id, manual.clone(), json!([node]), json!([])).await;
        h.approve(id).await;
        h.engine
            .start(StartRequest {
                workflow_id: id.into(),
                ..Default::default()
            })
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = std::time::Instant::now();
    h.engine.shutdown(Duration::from_secs(5)).await;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(h.runs_of("lento").await[0].state, RunState::Interrupted);
    assert_eq!(
        h.runs_of("pregunta").await[0].state,
        RunState::WaitingForHuman
    );
    let late = h
        .engine
        .start(StartRequest {
            workflow_id: "lento".into(),
            ..Default::default()
        })
        .await;
    assert!(late.is_err(), "cerrando no entra nada nuevo");
}

#[tokio::test]
async fn a_run_waiting_for_an_event_receives_it_even_while_triggers_are_paused() {
    let h = Harness::new(SchedulerConfig::default());
    let id = h
        .add(
            "espera",
            json!([{"id": "m", "type": "trigger.manual", "params": {}}]),
            json!([
                {"id": "e", "type": "flow.wait_for_event",
                 "params": {"event": "run_completed", "timeout": "1m"}},
                notify("n", "terminó")
            ]),
            json!([{"from": "e", "to": "n", "port": "received"}]),
        )
        .await;
    h.approve(&id).await;
    h.scheduler
        .configure(SchedulerConfig {
            paused: true,
            ..SchedulerConfig::default()
        })
        .await
        .unwrap();
    h.engine
        .start(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await
        .unwrap();
    h.settle().await;
    assert!(h.host.titles().is_empty(), "todavía no llegó el evento");
    // Otro evento no alcanza.
    h.scheduler.hook("run_failed", None, "", &[]).await.unwrap();
    h.settle().await;
    assert!(h.host.titles().is_empty());
    h.scheduler
        .hook("run_completed", None, "listo", &[])
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.host.titles(), ["terminó"]);
}

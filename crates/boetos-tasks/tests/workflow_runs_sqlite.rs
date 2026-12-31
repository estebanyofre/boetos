use boetos_tasks::SqliteRepository;
use boetos_workflows::{
    SaveWorkflow, Workflow, WorkflowOrigin, WorkflowStatus, WorkflowStore,
    engine::{
        RunRecord, RunState, RunStore, StepRecord, StepState,
        scheduler::{PollState, SchedulerStore, TriggerState},
    },
};
use rusqlite::Connection;
use serde_json::{Value, json};

fn definition(id: &str) -> Workflow {
    serde_json::from_value(json!({
        "schema": "boetos.workflow/v1",
        "id": id,
        "name": id,
        "triggers": [{"id": "t", "type": "trigger.manual", "params": {}}],
        "nodes": [{"id": "n", "type": "const", "params": {"value": 1}}],
        "edges": []
    }))
    .unwrap()
}

async fn open_with(ids: &[&str]) -> (tempfile::TempDir, SqliteRepository, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repo = SqliteRepository::open(&path).await.unwrap();
    for id in ids {
        repo.save(SaveWorkflow {
            definition: definition(id),
            author: WorkflowOrigin::User,
            now: 1,
        })
        .await
        .unwrap();
    }
    (dir, repo, path)
}

fn run(id: &str, workflow: &str, state: RunState, started_at: u64) -> RunRecord {
    RunRecord {
        id: id.into(),
        workflow_id: workflow.into(),
        version: 1,
        hash: "h".into(),
        trigger_kind: "manual".into(),
        state,
        dry_run: false,
        inputs: json!({"a": 1}),
        trigger: json!({"kind": "manual"}),
        output: Value::Null,
        error: None,
        started_at,
        ended_at: None,
        duration_ms: 0,
        tokens: 0,
        resumed_from: None,
    }
}

/// La inserción y el consumo del pendiente se revierten juntos con cualquier error.
#[tokio::test]
async fn scheduled_workflow_admission_survives_a_failed_insert_and_a_restart() {
    let (_dir, repo, path) = open_with(&["wf"]).await;
    repo.set_status("wf", WorkflowStatus::Approved, 2)
        .await
        .unwrap();
    repo.set_status("wf", WorkflowStatus::Active, 3)
        .await
        .unwrap();
    repo.save_trigger(
        "wf",
        "t",
        &TriggerState {
            version: 1,
            next_fire_at: Some(180),
            last_measurement_at: None,
            measurements: 0,
            last_error: None,
            poll: PollState::default(),
            pending_at: Some(120),
            pending_until: Some(180),
            pending_reason: None,
            last_skip_at: None,
            last_skip_reason: None,
        },
    )
    .await
    .unwrap();
    {
        let sql = Connection::open(&path).unwrap();
        sql.execute_batch(
            "CREATE TRIGGER abort_run BEFORE INSERT ON workflow_run
            BEGIN SELECT RAISE(ABORT,'prueba'); END;",
        )
        .unwrap();
        assert!(
            repo.admit_trigger(&repo, &run("fallo", "wf", RunState::Running, 120), "t", 120)
                .await
                .is_err()
        );
        sql.execute_batch("DROP TRIGGER abort_run;").unwrap();
    }
    drop(repo);
    let repo = SqliteRepository::open(&path).await.unwrap();
    let pending = repo.load_trigger("wf", "t").await.unwrap().unwrap();
    assert_eq!(pending.pending_at, Some(120));
    let one = run("uno", "wf", RunState::Running, 130);
    let two = run("dos", "wf", RunState::Running, 131);
    let (one, two) = tokio::join!(
        repo.admit_trigger(&repo, &one, "t", 120),
        repo.admit_trigger(&repo, &two, "t", 120)
    );
    assert_ne!(one.unwrap(), two.unwrap());
    assert_eq!(repo.list_runs("wf", 10).await.unwrap().len(), 1);
    assert_eq!(
        repo.load_trigger("wf", "t")
            .await
            .unwrap()
            .unwrap()
            .pending_at,
        None
    );
}

fn step(run_id: &str, seq: u32, path: &str) -> StepRecord {
    StepRecord {
        run_id: run_id.into(),
        seq,
        path: path.into(),
        node_id: path.rsplit('/').next().unwrap().into(),
        node_type: "notify.toast".into(),
        attempt: 1,
        state: StepState::Completed,
        input: json!({"title": "x"}),
        output: json!({"shown": true}),
        error: None,
        ports: vec!["out".into()],
        started_at: 10,
        duration_ms: 5,
        tokens: 3,
        untrusted: true,
        note: Some("nota".into()),
        idempotency_key: format!("{run_id}:{path}:1"),
    }
}

fn count(path: &std::path::Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[tokio::test]
async fn a_run_round_trips_and_updates_in_place() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    let mut original = run("r1", "wf", RunState::Running, 100);
    RunStore::create_run(&repo, &original).await.unwrap();
    assert_eq!(repo.get_run("r1").await.unwrap().unwrap(), original);

    original.state = RunState::Completed;
    original.output = json!({"ok": [1, 2]});
    original.ended_at = Some(110);
    original.duration_ms = 9_000;
    original.tokens = 42;
    repo.update_run(&original).await.unwrap();
    assert_eq!(repo.get_run("r1").await.unwrap().unwrap(), original);
    assert!(repo.get_run("nada").await.unwrap().is_none());
}

#[tokio::test]
async fn updating_a_missing_run_is_not_found() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    let error = repo
        .update_run(&run("fantasma", "wf", RunState::Failed, 1))
        .await
        .unwrap_err();
    assert_eq!(error, boetos_workflows::StoreError::NotFound);
}

#[tokio::test]
async fn steps_come_back_in_order_with_every_field() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    RunStore::create_run(&repo, &run("r1", "wf", RunState::Running, 1))
        .await
        .unwrap();
    repo.append_step(&step("r1", 1, "b")).await.unwrap();
    repo.append_step(&step("r1", 0, "a")).await.unwrap();
    let steps = repo.steps("r1").await.unwrap();
    assert_eq!(
        steps.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(steps[0], step("r1", 0, "a"));
}

#[tokio::test]
async fn runs_list_newest_first_and_respect_the_limit() {
    let (_dir, repo, _) = open_with(&["wf", "otro"]).await;
    for (id, at) in [("r1", 10), ("r2", 30), ("r3", 20)] {
        RunStore::create_run(&repo, &run(id, "wf", RunState::Completed, at))
            .await
            .unwrap();
    }
    RunStore::create_run(&repo, &run("x", "otro", RunState::Completed, 99))
        .await
        .unwrap();
    let ids: Vec<String> = repo
        .list_runs("wf", 2)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["r2", "r3"]);
    RunStore::create_run(&repo, &run("same-second", "wf", RunState::Failed, 30))
        .await
        .unwrap();
    let latest = repo.latest_run_states().await.unwrap();
    assert_eq!(latest["wf"], (RunState::Failed, 30));
    assert_eq!(latest["otro"], (RunState::Completed, 99));
}

#[tokio::test]
async fn state_is_per_workflow_and_overwrites() {
    let (_dir, repo, _) = open_with(&["a", "b"]).await;
    repo.state_set("a", "n", &json!(1), 1).await.unwrap();
    repo.state_set("a", "n", &json!({"x": 2}), 2).await.unwrap();
    repo.state_set("b", "n", &json!("otro"), 2).await.unwrap();
    assert_eq!(repo.state_all("a").await.unwrap()["n"], json!({"x": 2}));
    assert_eq!(repo.state_all("b").await.unwrap()["n"], json!("otro"));
    assert!(repo.state_all("nadie").await.unwrap().is_empty());
}

#[tokio::test]
async fn interrupt_live_only_touches_queued_and_running() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    for (id, state) in [
        ("q", RunState::Queued),
        ("r", RunState::Running),
        ("c", RunState::Completed),
        ("f", RunState::Failed),
    ] {
        RunStore::create_run(&repo, &run(id, "wf", state, 1))
            .await
            .unwrap();
    }
    assert_eq!(repo.interrupt_live(50).await.unwrap(), 2);
    let state = |id: &'static str| {
        let repo = &repo;
        async move { repo.get_run(id).await.unwrap().unwrap() }
    };
    assert_eq!(state("q").await.state, RunState::Interrupted);
    assert_eq!(state("r").await.ended_at, Some(50));
    assert_eq!(state("c").await.state, RunState::Completed);
    assert_eq!(state("f").await.state, RunState::Failed);
}

#[tokio::test]
async fn usage_counts_real_runs_only_inside_the_window() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    let mut real = run("real", "wf", RunState::Completed, 100);
    real.tokens = 10;
    let mut old = run("old", "wf", RunState::Completed, 5);
    old.tokens = 1000;
    let mut dry = run("dry", "wf", RunState::Completed, 100);
    dry.dry_run = true;
    dry.tokens = 1000;
    let ignored = run("ign", "wf", RunState::Ignored, 100);
    for r in [real, old, dry, ignored] {
        RunStore::create_run(&repo, &r).await.unwrap();
    }
    let usage = repo.usage_since("wf", 50).await.unwrap();
    assert_eq!((usage.runs, usage.tokens), (1, 10));
}

#[tokio::test]
async fn reservations_survive_reopen_and_meter_the_time_of_the_call() {
    use boetos_workflows::engine::TokenRequest;

    let (_dir, repo, path) = open_with(&["wf"]).await;
    let mut paused = run("long", "wf", RunState::WaitingForHuman, 1);
    paused.tokens = 3;
    RunStore::create_run(&repo, &paused).await.unwrap();
    let next = run("next", "wf", RunState::Running, 100_000);
    RunStore::create_run(&repo, &next).await.unwrap();
    let request = TokenRequest {
        key: "first".into(),
        run_id: paused.id.clone(),
        at: 100_000,
        input: 5,
        max_output: 30,
        min_output: 1,
        run_limit: 50,
        daily_limit: 50,
    };
    assert_eq!(
        repo.reserve_tokens(request.clone()).await.unwrap().unwrap(),
        30
    );
    assert_eq!(repo.usage_since("wf", 10_000).await.unwrap().tokens, 35);
    drop(repo);

    let repo = SqliteRepository::open(path).await.unwrap();
    let another = TokenRequest {
        key: "second".into(),
        run_id: next.id.clone(),
        ..request
    };
    assert_eq!(repo.reserve_tokens(another).await.unwrap().unwrap(), 10);
    assert_eq!(repo.usage_since("wf", 10_000).await.unwrap().tokens, 50);
    assert_eq!(repo.usage_since("wf", 100_001).await.unwrap().tokens, 0);
    paused.state = RunState::Cancelled;
    repo.update_run(&paused).await.unwrap();
    assert_eq!(repo.get_run(&paused.id).await.unwrap().unwrap().tokens, 38);
    repo.settle_tokens("second", 7).await.unwrap();
    repo.settle_tokens("second", 7).await.unwrap();
    assert_eq!(repo.usage_since("wf", 10_000).await.unwrap().tokens, 42);
    assert_eq!(repo.get_run(&next.id).await.unwrap().unwrap().tokens, 7);
}

#[tokio::test]
async fn deleting_a_workflow_removes_its_runs_steps_and_state() {
    let (_dir, repo, path) = open_with(&["wf"]).await;
    RunStore::create_run(&repo, &run("r1", "wf", RunState::Completed, 1))
        .await
        .unwrap();
    repo.append_step(&step("r1", 0, "a")).await.unwrap();
    repo.state_set("wf", "k", &json!(1), 1).await.unwrap();
    assert!(repo.delete("wf").await.unwrap());
    for table in ["workflow_run", "workflow_step", "workflow_state"] {
        assert_eq!(count(&path, table), 0, "{table}");
    }
}

#[tokio::test]
async fn the_database_rejects_unknown_states() {
    let (_dir, _repo, path) = open_with(&["wf"]).await;
    let db = Connection::open(&path).unwrap();
    let bad = db.execute(
        "INSERT INTO workflow_run(id,workflow_id,version,hash,trigger_kind,state,inputs,trigger,output,started_at) \
         VALUES('x','wf',1,'h','manual','volando','{}','{}','null',1)",
        [],
    );
    assert!(bad.is_err());
}

#[tokio::test]
async fn waiting_runs_persist_and_are_not_interrupted() {
    let (_dir, repo, _path) = open_with(&["wf"]).await;
    let waiting = run("w", "wf", RunState::WaitingForHuman, 10);
    RunStore::create_run(&repo, &waiting).await.unwrap();
    let mut pause = step("w", 0, "pregunta");
    pause.state = StepState::Waiting;
    repo.append_step(&pause).await.unwrap();

    assert_eq!(repo.interrupt_live(50).await.unwrap(), 0);
    assert_eq!(repo.list_waiting().await.unwrap(), vec![waiting]);
    assert_eq!(repo.steps("w").await.unwrap(), vec![pause]);
}

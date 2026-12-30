use boetos_tasks::SqliteRepository;
use boetos_workflows::{
    SaveWorkflow, Workflow, WorkflowOrigin, WorkflowStore,
    engine::scheduler::{PollState, SchedulerConfig, SchedulerStore, TriggerState},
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

fn count(path: &std::path::Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// Un cursor con todo cargado: valor anterior `null` explícito, ids vistos y un
/// candidato esperando para `for`.
fn loaded() -> TriggerState {
    TriggerState {
        version: 3,
        next_fire_at: Some(1_700_000_060),
        last_measurement_at: Some(1_700_000_000),
        measurements: 7,
        last_error: None,
        poll: serde_json::from_value(json!({
            "previous": null,
            "seen": ["huella-a", "huella-b"],
            "pending": {"value": {"unread": 3}, "since": 1_700_000_000}
        }))
        .unwrap(),
        pending_at: None,
        pending_until: None,
        pending_reason: None,
        last_skip_at: None,
        last_skip_reason: None,
    }
}

#[tokio::test]
async fn a_cursor_round_trips_with_every_field() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    assert!(repo.load_trigger("wf", "sondeo").await.unwrap().is_none());
    let state = loaded();
    repo.save_trigger("wf", "sondeo", &state).await.unwrap();
    assert_eq!(
        repo.load_trigger("wf", "sondeo").await.unwrap(),
        Some(state)
    );

    // Un cursor sin nada medido también.
    let empty = TriggerState {
        version: 3,
        next_fire_at: None,
        last_measurement_at: None,
        measurements: 0,
        last_error: Some("la sonda no midió".into()),
        poll: PollState::default(),
        pending_at: None,
        pending_until: None,
        pending_reason: None,
        last_skip_at: None,
        last_skip_reason: None,
    };
    repo.save_trigger("wf", "sondeo", &empty).await.unwrap();
    assert_eq!(
        repo.load_trigger("wf", "sondeo").await.unwrap(),
        Some(empty)
    );
}

#[tokio::test]
async fn cursors_are_per_workflow_and_trigger_and_reset_removes_only_one_workflow() {
    let (_dir, repo, _) = open_with(&["a", "b"]).await;
    for (workflow, trigger) in [("a", "uno"), ("a", "dos"), ("b", "uno")] {
        repo.save_trigger(workflow, trigger, &loaded())
            .await
            .unwrap();
    }
    repo.reset_triggers("a").await.unwrap();
    assert!(repo.load_trigger("a", "uno").await.unwrap().is_none());
    assert!(repo.load_trigger("a", "dos").await.unwrap().is_none());
    assert!(repo.load_trigger("b", "uno").await.unwrap().is_some());
    let all = SchedulerStore::triggers(&repo).await.unwrap();
    assert_eq!(
        all.iter()
            .map(|(w, t, _)| format!("{w}/{t}"))
            .collect::<Vec<_>>(),
        ["b/uno"]
    );
}

#[tokio::test]
async fn config_defaults_until_saved_and_survives_reopening() {
    let (dir, repo, path) = open_with(&["wf"]).await;
    assert_eq!(repo.config().await.unwrap(), SchedulerConfig::default());
    let saved = SchedulerConfig {
        paused: true,
        runs_per_hour: 12,
        simultaneous: 2,
    };
    repo.save_config(&saved).await.unwrap();
    assert_eq!(repo.config().await.unwrap(), saved);
    // Se guarda una sola fila (id = 1).
    repo.save_config(&SchedulerConfig::default()).await.unwrap();
    assert_eq!(count(&path, "workflow_scheduler"), 1);
    assert_eq!(repo.config().await.unwrap(), SchedulerConfig::default());
    drop(repo);
    let reopened = SqliteRepository::open(&path).await.unwrap();
    reopened.save_config(&saved).await.unwrap();
    assert_eq!(reopened.config().await.unwrap(), saved);
    drop(dir);
}

#[tokio::test]
async fn out_of_range_values_in_the_database_are_brought_back_into_range() {
    let (_dir, repo, path) = open_with(&["wf"]).await;
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO workflow_scheduler(id,paused,runs_per_hour,simultaneous) VALUES(1,1,0,99999)",
            [],
        )
        .unwrap();
    let config = repo.config().await.unwrap();
    assert_eq!(config.runs_per_hour, 1);
    assert_eq!(config.simultaneous, 1000);
}

#[tokio::test]
async fn deleting_a_workflow_removes_its_cursors() {
    let (_dir, repo, path) = open_with(&["wf"]).await;
    repo.save_trigger("wf", "t", &loaded()).await.unwrap();
    assert!(repo.delete("wf").await.unwrap());
    assert_eq!(count(&path, "workflow_trigger_state"), 0);
}

#[tokio::test]
async fn the_value_field_keeps_json_types() {
    let (_dir, repo, _) = open_with(&["wf"]).await;
    let mut state = loaded();
    state.poll.previous = Some(Value::Array(vec![json!({"id": "x", "n": 1.5})]));
    repo.save_trigger("wf", "t", &state).await.unwrap();
    let back = repo.load_trigger("wf", "t").await.unwrap().unwrap();
    assert_eq!(back.poll.previous, state.poll.previous);
}

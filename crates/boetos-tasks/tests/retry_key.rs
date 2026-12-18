use boetos_tasks::{
    ErrorCode, MemoryRepository, RepositoryError, SqliteRepository, StartTaskInput, TaskRepository,
    TaskStore, Transition,
};
use serde_json::json;

#[tokio::test]
async fn memory_retries_by_stable_key() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_retries_by_stable_key() {
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    contract(&repository).await;
}

fn review(plan: &str, key: Option<&str>) -> StartTaskInput {
    StartTaskInput {
        objective: "Review".into(),
        payload: json!({ "review_plan_id": plan }),
        retry_key: key.map(str::to_owned),
    }
}

async fn fail(store: &dyn TaskStore, attempt_id: &str) {
    store
        .transition(attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    store
        .transition(attempt_id, Transition::Fail(ErrorCode::ProviderUnavailable))
        .await
        .unwrap()
        .unwrap();
}

async fn contract(store: &dyn TaskStore) {
    let created = store
        .register("request", &review("plan-a", Some("review:selection-1")))
        .await
        .unwrap();
    fail(store, &created.ids.attempt_id).await;
    let task_id = &created.ids.task_id;

    // The stable key replaces the ephemeral payload in the comparison.
    let other_plan = review("plan-b", Some("review:selection-1"));
    let retry = store.retry(task_id, &other_plan).await.unwrap();
    assert_eq!(&retry.ids.task_id, task_id);
    fail(store, &retry.ids.attempt_id).await;
    assert_eq!(
        store
            .get_task(task_id)
            .await
            .unwrap()
            .unwrap()
            .attempts
            .len(),
        2
    );

    let different_key = review("plan-a", Some("review:selection-2"));
    assert!(matches!(
        store.retry(task_id, &different_key).await,
        Err(RepositoryError::RetryInputMismatch)
    ));
    let mut different_objective = other_plan.clone();
    different_objective.objective = "Another".into();
    assert!(matches!(
        store.retry(task_id, &different_objective).await,
        Err(RepositoryError::RetryInputMismatch)
    ));
    // Without a key the payload still has to match exactly, as before.
    assert!(matches!(
        store.retry(task_id, &review("plan-a", None)).await,
        Err(RepositoryError::RetryInputMismatch)
    ));

    // Idempotent registration still compares the whole input.
    assert!(matches!(
        store.register("request", &other_plan).await,
        Err(RepositoryError::RequestConflict)
    ));
    assert!(matches!(
        store.register("blank", &review("plan-a", Some("  "))).await,
        Err(RepositoryError::InvalidInput)
    ));
}

#[tokio::test]
async fn a_task_without_key_ignores_a_key_on_retry() {
    let store = MemoryRepository::default();
    let created = store
        .register("request", &review("plan-a", None))
        .await
        .unwrap();
    fail(&store, &created.ids.attempt_id).await;
    assert!(matches!(
        store
            .retry(&created.ids.task_id, &review("plan-a", Some("review:x")))
            .await,
        Err(RepositoryError::RetryInputMismatch)
    ));
}

#[test]
fn an_absent_key_does_not_change_the_serialized_input() {
    let value = serde_json::to_value(StartTaskInput::new("Summarize")).unwrap();
    assert!(
        value.get("retry_key").is_none(),
        "old fingerprints must stay valid"
    );
}

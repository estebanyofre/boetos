use std::{sync::Arc, time::Duration};

use boetos_tasks::{
    ActivityEvent, ActivityReader, AttemptMetadata, AttemptState, ControlledExecutor, ErrorCode,
    ExecutionOutcome, MemoryRepository, SqliteRepository, Stage, StartTaskInput, TaskResult,
    TaskService, TaskStore, TimeLimits, Transition,
};
use serde_json::json;
use tokio::sync::broadcast;

#[tokio::test]
async fn memory_persists_attempt_metadata() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_persists_attempt_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repository = SqliteRepository::open(&path).await.unwrap();
    contract(&repository).await;
    drop(repository);
    // The values survive a reopen, not only a read in the same process.
    let reopened = SqliteRepository::open(&path).await.unwrap();
    let snapshot = reopened.snapshot().await.unwrap();
    assert_eq!(
        snapshot.tasks[0].attempts[0].metadata.model.as_deref(),
        Some("model-1")
    );
}

async fn contract(store: &dyn TaskStore) {
    let input = StartTaskInput::new("Summarize");
    let ids = store.register("request", &input).await.unwrap().ids;
    let id = &ids.attempt_id;
    store
        .transition(id, Transition::Run)
        .await
        .unwrap()
        .unwrap();

    store
        .record_metadata(
            id,
            &AttemptMetadata {
                provider_id: Some("provider-a".into()),
                model: Some("model-1".into()),
                prompt_version: Some("review-v1".into()),
                params: Some(json!({ "temperature": 0.2, "api_key": "sk-secret", "nested": { "access_token": "x", "max_tokens": 800 } })),
                ..AttemptMetadata::default()
            },
        )
        .await
        .unwrap();
    let running = store
        .get_task(&ids.task_id)
        .await
        .unwrap()
        .unwrap()
        .attempts[0]
        .metadata
        .clone();
    assert_eq!(running.model.as_deref(), Some("model-1"));
    assert_eq!(
        running.params,
        Some(json!({ "temperature": 0.2, "nested": { "max_tokens": 800 } })),
        "credential-like keys must not be stored"
    );

    // A transition that is not allowed must not write its metadata.
    let rejected = AttemptMetadata {
        input_tokens: Some(1),
        ..AttemptMetadata::default()
    };
    assert!(
        store
            .transition_with_metadata(id, Transition::ConfirmCancellation, &rejected)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .get_task(&ids.task_id)
            .await
            .unwrap()
            .unwrap()
            .attempts[0]
            .metadata
            .input_tokens,
        None
    );

    let usage = AttemptMetadata {
        input_tokens: Some(1200),
        output_tokens: Some(300),
        first_token_ms: Some(420),
        duration_ms: Some(2500),
        ..AttemptMetadata::default()
    };
    let event = store
        .transition_with_metadata(id, Transition::Fail(ErrorCode::InvalidOutput), &usage)
        .await
        .unwrap()
        .unwrap();
    let snapshot = store.snapshot().await.unwrap();
    let attempt = &snapshot.tasks[0].attempts[0];
    assert_eq!(snapshot.cursor, event.seq);
    assert_eq!(attempt.state, AttemptState::Failed);
    assert_eq!(attempt.metadata.provider_id.as_deref(), Some("provider-a"));
    assert_eq!(
        attempt.metadata.prompt_version.as_deref(),
        Some("review-v1")
    );
    assert_eq!(attempt.metadata.input_tokens, Some(1200));
    assert_eq!(attempt.metadata.output_tokens, Some(300));
    assert_eq!(attempt.metadata.first_token_ms, Some(420));
    assert_eq!(attempt.metadata.duration_ms, Some(2500));

    // Late data for a finished attempt is ignored.
    let late = AttemptMetadata {
        model: Some("late".into()),
        ..AttemptMetadata::default()
    };
    store.record_metadata(id, &late).await.unwrap();
    let after = store.get_task(&ids.task_id).await.unwrap().unwrap();
    assert_eq!(after.attempts[0].metadata.model.as_deref(), Some("model-1"));
    assert!(store.record_metadata("missing", &late).await.is_err());
}

#[test]
fn oversized_params_are_dropped_and_text_is_bounded() {
    let metadata = AttemptMetadata {
        model: Some("m".repeat(500)),
        params: Some(json!({ "blob": "x".repeat(20_000) })),
        ..AttemptMetadata::default()
    };
    let clean = metadata.sanitized();
    assert_eq!(clean.model.map(|model| model.len()), Some(200));
    assert_eq!(clean.params, None);
}

fn service() -> (
    TaskService,
    tokio::sync::mpsc::Receiver<boetos_tasks::ControlledRun>,
) {
    let (executor, runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits::default(),
    );
    (service, runs)
}

async fn terminal(activity: &mut broadcast::Receiver<ActivityEvent>) -> ActivityEvent {
    loop {
        let event = activity.recv().await.unwrap();
        if event.state.is_terminal() {
            return event;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_service_records_executor_metadata_latency_and_duration() {
    let (service, mut runs) = service();
    let mut activity = service.subscribe_activity();
    let mut stream = service.subscribe_stream();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    run.observer
        .metadata(AttemptMetadata {
            provider_id: Some("provider-a".into()),
            model: Some("model-1".into()),
            prompt_version: Some("review-v1".into()),
            ..AttemptMetadata::default()
        })
        .await;
    run.observer.stage(Stage::Sending).await;
    tokio::time::advance(Duration::from_millis(250)).await;
    run.observer.provider_data(Some("draft".into())).await;
    stream.recv().await.unwrap();
    tokio::time::advance(Duration::from_millis(150)).await;
    run.observer
        .metadata(AttemptMetadata {
            input_tokens: Some(10),
            output_tokens: Some(5),
            ..AttemptMetadata::default()
        })
        .await;
    run.finish(ExecutionOutcome::Completed(TaskResult::summary("Done")))
        .unwrap();
    assert_eq!(terminal(&mut activity).await.state, AttemptState::Completed);

    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    let metadata = &task.attempts[0].metadata;
    assert_eq!(metadata.model.as_deref(), Some("model-1"));
    assert_eq!(metadata.input_tokens, Some(10));
    assert_eq!(metadata.output_tokens, Some(5));
    assert_eq!(metadata.first_token_ms, Some(250));
    assert_eq!(metadata.duration_ms, Some(400));
}

#[tokio::test(start_paused = true)]
async fn failed_attempts_keep_their_metadata() {
    let (service, mut runs) = service();
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    run.observer
        .metadata(AttemptMetadata {
            model: Some("model-1".into()),
            ..AttemptMetadata::default()
        })
        .await;
    tokio::time::advance(Duration::from_millis(40)).await;
    run.finish(ExecutionOutcome::Failed(ErrorCode::ProviderUnavailable))
        .unwrap();
    assert_eq!(terminal(&mut activity).await.state, AttemptState::Failed);

    let attempt = &service
        .get_task(&started.task_id)
        .await
        .unwrap()
        .unwrap()
        .attempts[0];
    assert_eq!(attempt.metadata.model.as_deref(), Some("model-1"));
    assert_eq!(attempt.metadata.duration_ms, Some(40));
    assert_eq!(attempt.metadata.first_token_ms, None);
}

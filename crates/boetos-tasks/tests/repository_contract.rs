use boetos_tasks::{
    AttemptState, EventType, MemoryRepository, RepositoryError, SqliteRepository, Stage,
    StartTaskInput, TaskResult, TaskStore, Transition,
};

#[tokio::test]
async fn memory_matches_repository_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_repository_contract() {
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    contract(&repository).await;
}

async fn contract(store: &dyn TaskStore) {
    let input = StartTaskInput::new("Summarize");
    let initial = store.snapshot().await.unwrap();
    let created = store.register("request-1", &input).await.unwrap();
    let task_id = &created.ids.task_id;
    let attempt_id = &created.ids.attempt_id;
    let queued = created.event.unwrap();
    assert_eq!(queued.seq, initial.cursor + 1);
    assert_eq!(queued.state, AttemptState::Queued);
    let same = store.register("request-1", &input).await.unwrap();
    assert_eq!(same.ids, created.ids);
    assert!(same.event.is_none());
    assert!(matches!(
        store
            .register("request-1", &StartTaskInput::new("Other"))
            .await,
        Err(RepositoryError::RequestConflict)
    ));
    assert!(matches!(
        store.register("request-2", &input).await,
        Err(RepositoryError::Busy)
    ));
    assert!(matches!(
        store.delete_task(task_id).await,
        Err(RepositoryError::Busy)
    ));
    assert!(
        store
            .transition(
                attempt_id,
                Transition::Complete(TaskResult::summary("Too soon"))
            )
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.snapshot().await.unwrap().cursor, queued.seq);

    let running = store
        .transition(attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    let stage = store
        .transition(attempt_id, Transition::Stage(Stage::Verifying))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stage.seq, running.seq + 1);
    assert_eq!(stage.event_type, EventType::StageChanged);
    let result = TaskResult::summary("Validated");
    let (completion, cancellation) = tokio::join!(
        store.transition(attempt_id, Transition::Complete(result.clone())),
        store.transition(attempt_id, Transition::RequestCancellation),
    );
    let completion = completion.unwrap();
    let cancellation = cancellation.unwrap();
    assert_ne!(completion.is_some(), cancellation.is_some());
    let committed = completion.or(cancellation).unwrap();
    let snapshot = store.snapshot().await.unwrap();
    let attempt = &snapshot.tasks[0].attempts[0];
    assert_eq!(snapshot.cursor, committed.seq);
    assert_eq!(attempt.state, committed.state);
    assert_eq!(attempt.stage, None);
    if attempt.state == AttemptState::Completed {
        assert_eq!(attempt.result.as_ref(), Some(&result));
        assert!(store.recover().await.unwrap().is_empty());
    } else {
        assert!(attempt.result.is_none());
        let recovered = store.recover().await.unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].state, AttemptState::Interrupted);
        assert!(store.recover().await.unwrap().is_empty());
    }
    assert!(matches!(
        store.retry(task_id, &StartTaskInput::new("Other")).await,
        Err(RepositoryError::RetryInputMismatch)
    ));
    let retry = store.retry(task_id, &input).await.unwrap();
    assert_ne!(retry.ids.attempt_id, *attempt_id);
    let replay = store.register("request-1", &input).await.unwrap();
    assert_eq!(replay.ids, created.ids);
    assert!(
        store
            .transition(
                attempt_id,
                Transition::Fail(boetos_tasks::ErrorCode::InvalidOutput)
            )
            .await
            .unwrap()
            .is_none()
    );
    let recovered = store.recover().await.unwrap();
    let task = store.get_task(task_id).await.unwrap().unwrap();
    assert_eq!(task.attempts.len(), 2);
    assert_eq!(task.attempts[1].number, 2);
    assert_eq!(task.attempts[1].state, AttemptState::Interrupted);
    let deletion = store.delete_task(task_id).await.unwrap();
    assert_eq!(deletion.seq, recovered[0].seq + 1);
    assert_eq!(deletion.event_type, EventType::TaskDeleted);
    assert!(store.get_task(task_id).await.unwrap().is_none());
    let snapshot = store.snapshot().await.unwrap();
    assert!(snapshot.tasks.is_empty());
    assert_eq!(snapshot.cursor, deletion.seq);
    let next = store.register("request-2", &input).await.unwrap();
    assert_eq!(next.event.unwrap().seq, deletion.seq + 1);
}

#[tokio::test]
async fn sqlite_reopens_existing_schema_and_recovers_an_active_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let started = {
        use boetos_tasks::TaskRepository;
        let repo = SqliteRepository::open(&path).await.unwrap();
        repo.register("request-1", &StartTaskInput::new("Persisted"))
            .await
            .unwrap()
    };
    use boetos_tasks::{ActivityReader, TaskRepository};
    let repo = SqliteRepository::open(&path).await.unwrap();
    let event = repo.recover().await.unwrap().pop().unwrap();
    assert_eq!(event.attempt_id, started.ids.attempt_id);
    assert_eq!(event.state, AttemptState::Interrupted);
    assert_eq!(repo.snapshot().await.unwrap().cursor, event.seq);
}

/// Sweeps the supervised delegation stages through one store: each one commits
/// a `stage_changed` event with its localization key, the attempt keeps the
/// latest stage while running, and a terminal transition clears it.
async fn delegation_stages_persist_and_clear(store: &dyn TaskStore) {
    let created = store
        .register("request-delegation", &StartTaskInput::new("Delegate"))
        .await
        .unwrap();
    let attempt_id = created.ids.attempt_id.as_str();
    store
        .transition(attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    for (stage, message_key) in [
        (Stage::Planning, "task.planning"),
        (Stage::Delegating, "task.delegating"),
        (Stage::Consolidating, "task.consolidating"),
    ] {
        let event = store
            .transition(attempt_id, Transition::Stage(stage))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.event_type, EventType::StageChanged);
        assert_eq!(event.stage, Some(stage));
        assert_eq!(event.message_key, message_key);
    }
    let task = store.get_task(created.ids.task_id.as_str()).await.unwrap();
    let task = task.as_ref().unwrap();
    assert_eq!(task.attempts[0].stage, Some(Stage::Consolidating));
    let completed = store
        .transition(
            attempt_id,
            Transition::Complete(TaskResult::summary("Merged")),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.stage, None);
    let task = store.get_task(created.ids.task_id.as_str()).await.unwrap();
    assert_eq!(task.unwrap().attempts[0].stage, None);
}

#[tokio::test]
async fn memory_and_sqlite_persist_delegation_stages() {
    delegation_stages_persist_and_clear(&MemoryRepository::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    delegation_stages_persist_and_clear(&repository).await;
}

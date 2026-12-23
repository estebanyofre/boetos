use std::{sync::Arc, time::Duration};

use boetos_tasks::{
    ActivityEvent, ActivityReader, ControlledExecutor, ErrorCode, EventType, ExecutionOutcome,
    MemoryRepository, SqliteRepository, StartTaskInput, TaskRepository, TaskService, TaskStore,
    TimeLimits, Transition,
};
use rusqlite::Connection;

const PAST: &str = "2026-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";

#[tokio::test]
async fn memory_matches_purge_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_purge_contract() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repository = SqliteRepository::open(&path).await.unwrap();
    contract(&repository).await;
    // The selective case needs history backdated by hand.
    selective(&repository, &path).await;
}

async fn finished_task(store: &(impl TaskStore + ?Sized), request: &str) -> (String, String) {
    let ids = store
        .register(request, &StartTaskInput::new("Summarize"))
        .await
        .unwrap()
        .ids;
    store
        .transition(&ids.attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    store
        .transition(
            &ids.attempt_id,
            Transition::Fail(ErrorCode::ProviderUnavailable),
        )
        .await
        .unwrap()
        .unwrap();
    (ids.task_id, ids.attempt_id)
}

async fn contract(store: &(impl TaskStore + boetos_tasks::FeedbackRepository + ?Sized)) {
    let (old, old_attempt) = finished_task(store, "old").await;
    let (recent, _recent_attempt) = finished_task(store, "recent").await;
    let active = store
        .register("active", &StartTaskInput::new("Live"))
        .await
        .unwrap()
        .ids;
    store
        .transition(&active.attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    store
        .save_feedback(&boetos_tasks::NewFeedback {
            task_id: old.clone(),
            attempt_id: old_attempt.clone(),
            rating: boetos_tasks::FeedbackRating::Up,
            reason: None,
        })
        .await
        .unwrap();

    // A cutoff before every activity purges nothing.
    let cursor = store.snapshot().await.unwrap().cursor;
    assert!(
        store
            .purge_history_before(PAST, 100)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.snapshot().await.unwrap().cursor, cursor);
    assert!(store.get_task(&old).await.unwrap().is_some());

    // A cutoff after every activity purges the terminal tasks and keeps the active one.
    let events = store.purge_history_before(FUTURE, 100).await.unwrap();
    assert_eq!(events.len(), 2, "both terminal tasks are purged");
    assert!(
        events
            .iter()
            .all(|event| event.event_type == EventType::TaskDeleted)
    );
    assert!(store.get_task(&old).await.unwrap().is_none());
    assert!(store.get_task(&recent).await.unwrap().is_none());
    assert!(store.get_task(&active.task_id).await.unwrap().is_some());
    assert_eq!(
        store.feedback_for_task(&old).await.unwrap(),
        Vec::new(),
        "ratings go with their task"
    );
    let snapshot = store.snapshot().await.unwrap();
    assert_eq!(
        snapshot.cursor,
        cursor + 2,
        "each tombstone advances the cursor"
    );
    // Leave the store idle for the caller (selective reuses the same store on SQLite).
    store
        .transition(&active.attempt_id, Transition::Interrupt)
        .await
        .unwrap()
        .unwrap();
}

/// Backdates one task by hand so the cutoff can separate old from recent.
async fn selective(repository: &SqliteRepository, path: &std::path::Path) {
    let (old, _) = finished_task(repository, "backdated-old").await;
    let (recent, _) = finished_task(repository, "kept-recent").await;
    let raw = Connection::open(path).unwrap();
    raw.execute(
        "UPDATE attempt SET ended_at = ? WHERE task_id = ?",
        rusqlite::params![PAST, old],
    )
    .unwrap();
    drop(raw);

    let events = repository
        .purge_history_before("2026-06-01T00:00:00Z", 100)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].task_id, old);
    assert!(repository.get_task(&old).await.unwrap().is_none());
    assert!(repository.get_task(&recent).await.unwrap().is_some());

    // The database still opens and serves a snapshot after the purge.
    let reopened = SqliteRepository::open(path).await.unwrap();
    let snapshot = reopened.snapshot().await.unwrap();
    assert!(snapshot.tasks.iter().any(|task| task.id == recent));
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

async fn terminal(activity: &mut tokio::sync::broadcast::Receiver<ActivityEvent>) -> ActivityEvent {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = activity.recv().await.unwrap();
            if event.state.is_terminal() {
                return event;
            }
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn the_service_purges_and_publishes_tombstones() {
    let (service, mut runs) = service();
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();

    // The active attempt is never purged.
    assert_eq!(service.purge_history_before(FUTURE).await.unwrap().len(), 0);
    service.cancel_task(&started.task_id).await.unwrap();
    run.cancelled().await;
    run.finish(ExecutionOutcome::Cancelled).unwrap();
    assert_eq!(
        terminal(&mut activity).await.state,
        boetos_tasks::AttemptState::Cancelled
    );

    // The purge publishes one tombstone per removed task on the activity channel.
    let events = service.purge_history_before(FUTURE).await.unwrap();
    assert_eq!(events.len(), 1);
    let published = activity.recv().await.unwrap();
    assert_eq!(published.event_type, EventType::TaskDeleted);
    assert_eq!(published.task_id, started.task_id);
    assert!(service.get_task(&started.task_id).await.unwrap().is_none());
    // A cutoff that removes nothing publishes nothing.
    assert_eq!(service.purge_history_before(PAST).await.unwrap().len(), 0);
    assert!(matches!(
        activity.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

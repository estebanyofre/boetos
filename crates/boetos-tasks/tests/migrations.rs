use boetos_tasks::{
    ActivityReader, AttemptState, RepositoryError, SqliteRepository, StartTaskInput,
    TaskRepository, TaskResult, Transition,
};
use rusqlite::Connection;

#[tokio::test]
async fn opening_a_database_with_a_newer_schema_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let future = Connection::open(&path).unwrap();
    future.pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(
        SqliteRepository::open(&path).await,
        Err(RepositoryError::Storage(_))
    ));
    let version = future
        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
        .unwrap();
    assert_eq!(version, 99);
}

#[tokio::test]
async fn failure_to_append_an_event_rolls_back_the_attempt_and_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let store = SqliteRepository::open(&path).await.unwrap();
    let registration = store
        .register("request", &StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let attempt_id = &registration.ids.attempt_id;
    let running = store
        .transition(attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();

    // Inject an SQLite write failure after the update and result insert.
    let fixture = Connection::open(&path).unwrap();
    fixture
        .execute_batch(
            "
        CREATE TRIGGER reject_event BEFORE INSERT ON task_event
        BEGIN SELECT RAISE(ABORT, 'fixture: event write failed'); END;
    ",
        )
        .unwrap();
    let result = TaskResult::summary("Validated");
    assert!(
        store
            .transition(attempt_id, Transition::Complete(result.clone()))
            .await
            .is_err()
    );
    let snapshot = store.snapshot().await.unwrap();
    assert_eq!(snapshot.cursor, running.seq);
    assert_eq!(snapshot.tasks[0].attempts[0].state, AttemptState::Running);
    assert!(snapshot.tasks[0].attempts[0].result.is_none());

    fixture.execute_batch("DROP TRIGGER reject_event").unwrap();
    let completed = store
        .transition(attempt_id, Transition::Complete(result))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.seq, running.seq + 1);
    assert_eq!(completed.state, AttemptState::Completed);
}

#[tokio::test]
async fn upgrading_a_version_1_database_keeps_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../migrations/0001_tasks.sql"))
            .unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        old.execute_batch(
            "INSERT INTO task (id, request_id, objective, request_fingerprint, created_at)
                 VALUES ('t1', 'r1', 'Old objective', 'fp', '2026-01-01T00:00:00Z');
             INSERT INTO attempt (id, task_id, attempt_no, state, model, input_tokens, created_at, ended_at)
                 VALUES ('a1', 't1', 1, 'interrupted', 'model-0', 7, '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z');",
        )
        .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    let task = store.get_task("t1").await.unwrap().unwrap();
    assert_eq!(task.objective, "Old objective");
    // Columns reserved by version 1 are read; the new duration is simply absent.
    assert_eq!(task.attempts[0].metadata.model.as_deref(), Some("model-0"));
    assert_eq!(task.attempts[0].metadata.input_tokens, Some(7));
    assert_eq!(task.attempts[0].metadata.duration_ms, None);
    let version: u32 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 4);
}

#[tokio::test]
async fn upgrading_a_version_2_database_keeps_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../migrations/0001_tasks.sql"))
            .unwrap();
        old.execute_batch(include_str!(
            "../migrations/0002_metadata_preferences_messages.sql"
        ))
        .unwrap();
        old.pragma_update(None, "user_version", 2).unwrap();
        old.execute_batch(
            "INSERT INTO task (id, request_id, objective, request_fingerprint, created_at)
                 VALUES ('t1', 'r1', 'Old objective', 'fp', '2026-01-01T00:00:00Z');
             INSERT INTO attempt (id, task_id, attempt_no, state, model, input_tokens, created_at, ended_at)
                 VALUES ('a1', 't1', 1, 'completed', 'model-0', 7, '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z');
             INSERT INTO task_result (attempt_id, output_schema_version, summary, result_json, references_json, validation_json, omissions_json)
                 VALUES ('a1', 1, 'Old summary', '{}', '[]', '{}', '[]');",
        )
        .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    let task = store.get_task("t1").await.unwrap().unwrap();
    assert_eq!(
        task.attempts[0].result.as_ref().unwrap().summary,
        "Old summary"
    );
    // The new table is usable and starts empty.
    use boetos_tasks::FeedbackRepository;
    assert_eq!(store.feedback_for_task("t1").await.unwrap(), Vec::new());
    let version: u32 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 4);
}

#[tokio::test]
async fn upgrading_a_version_3_database_keeps_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../migrations/0001_tasks.sql"))
            .unwrap();
        old.execute_batch(include_str!(
            "../migrations/0002_metadata_preferences_messages.sql"
        ))
        .unwrap();
        old.execute_batch(include_str!("../migrations/0003_feedback.sql"))
            .unwrap();
        old.pragma_update(None, "user_version", 3).unwrap();
        old.execute_batch(
            "INSERT INTO task (id, request_id, objective, request_fingerprint, created_at)
                 VALUES ('t1', 'r1', 'Old objective', 'fp', '2026-01-01T00:00:00Z');
             INSERT INTO attempt (id, task_id, attempt_no, state, created_at, ended_at)
                 VALUES ('a1', 't1', 1, 'completed', '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z');
             INSERT INTO feedback (id, task_id, attempt_id, rating, created_at, updated_at)
                 VALUES ('f1', 't1', 'a1', 'up', '2026-01-01T00:00:02Z', '2026-01-01T00:00:02Z');",
        )
        .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    // The rating survives; the new tables are usable and start empty.
    use boetos_tasks::{CatalogRepository, FeedbackRepository, ProfileRepository};
    let feedback = store.feedback_for_task("t1").await.unwrap();
    assert_eq!(feedback.len(), 1);
    assert_eq!(feedback[0].rating, boetos_tasks::FeedbackRating::Up);
    assert_eq!(store.list_profiles(0).await.unwrap(), Vec::new());
    assert_eq!(store.catalog_items().await.unwrap(), Vec::new());
    let version: u32 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 4);
}

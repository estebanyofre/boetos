//! Consumo, topes y purga del historial sobre SQLite.
use std::sync::Arc;

use boetos_tasks::{
    ControlledExecutor, ConversationRepository, HistoryCount, MessageRole, ModelUsage,
    RunAuthority, RunLimits, RunSource, RunState, SqliteRepository, TaskService, TaskStore,
    TimeLimits, utc_from_secs,
};
use rusqlite::Connection;

const CUTOFF: u64 = 1_000;

async fn open() -> (Arc<SqliteRepository>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    (Arc::new(db), dir)
}

fn raw(dir: &tempfile::TempDir) -> Connection {
    Connection::open(dir.path().join("t.sqlite")).unwrap()
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Una ejecución creada en `at`; con `end`, terminada en ese instante.
async fn run(
    db: &SqliteRepository,
    parent: Option<String>,
    chat: Option<String>,
    at: u64,
    end: Option<u64>,
) -> String {
    let agent = db
        .ensure_main_agent("Boetos".into(), "x".into(), 1)
        .await
        .unwrap();
    let authority = RunAuthority {
        conversation_id: chat,
        ..RunAuthority::default()
    };
    let id = db
        .create_run(
            agent.id,
            parent,
            RunSource::Chat,
            "algo".into(),
            authority,
            at,
        )
        .await
        .unwrap()
        .id;
    db.append_run_step(id.clone(), boetos_tasks::StepKind::Model, "paso".into(), at)
        .await
        .unwrap();
    if let Some(end) = end {
        db.finish_run(id.clone(), RunState::Completed, None, None, end)
            .await
            .unwrap();
    }
    id
}

fn spent(input: u64, output: u64, estimated: bool) -> ModelUsage {
    ModelUsage {
        provider: "openai".into(),
        model: "m".into(),
        input_tokens: input,
        output_tokens: output,
        estimated,
    }
}

#[tokio::test]
async fn usage_adds_up_per_run_and_stays_with_its_message() {
    let (db, dir) = open().await;
    let id = run(&db, None, None, 10, None).await;
    let before = db.run(id.clone()).await.unwrap();
    assert_eq!((before.model, before.input_tokens), (None, 0));

    db.add_run_usage(id.clone(), spent(100, 20, false))
        .await
        .unwrap();
    db.add_run_usage(id.clone(), spent(50, 5, true))
        .await
        .unwrap();
    db.add_run_usage(id.clone(), spent(1, 1, false))
        .await
        .unwrap();
    let after = db.run(id).await.unwrap();
    assert_eq!((after.input_tokens, after.output_tokens), (151, 26));
    assert_eq!(after.provider.as_deref(), Some("openai"));
    assert!(
        after.tokens_estimated,
        "una sola estimación marca todo el total"
    );

    let chat = db.create_conversation("x").await.unwrap();
    let message = db
        .append_message(&chat.id, MessageRole::Assistant, "hola")
        .await
        .unwrap();
    assert_eq!(db.message_usage(message.id.clone()).await.unwrap(), None);
    db.save_message_usage(message.id.clone(), spent(7, 3, false))
        .await
        .unwrap();
    assert_eq!(
        db.message_usage(message.id).await.unwrap(),
        Some(spent(7, 3, false))
    );
    db.delete_conversation(&chat.id, boetos_tasks::DeleteTasks::Detach)
        .await
        .unwrap();
    assert_eq!(count(&raw(&dir), "SELECT COUNT(*) FROM message_usage"), 0);
}

#[tokio::test]
async fn limits_have_defaults_and_cannot_be_removed() {
    let (db, _dir) = open().await;
    assert_eq!(db.run_limits().await.unwrap(), RunLimits::default());
    let mine = RunLimits {
        max_secs: 60,
        max_tokens: 5_000,
    };
    db.set_run_limits(mine).await.unwrap();
    assert!(
        db.set_run_limits(RunLimits {
            max_secs: 0,
            ..mine
        })
        .await
        .is_err()
    );
    assert_eq!(db.run_limits().await.unwrap(), mine);
}

#[tokio::test]
async fn live_runs_come_first_even_if_many_newer_ones_finished() {
    let (db, _dir) = open().await;
    let live = run(&db, None, None, 1, None).await;
    for at in 10..15 {
        run(&db, None, None, at, Some(at)).await;
    }
    let runs = db.runs(3).await.unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].id, live);
    assert_eq!((runs[1].created_at, runs[2].created_at), (14, 13));
    assert_eq!(db.live_runs().await.unwrap(), 1);
}

#[tokio::test]
async fn the_purge_deletes_exactly_what_the_preview_announced() {
    let (db, dir) = open().await;
    let pinned = db.create_conversation("fijado").await.unwrap();
    db.set_conversation_pinned(&pinned.id, true).await.unwrap();
    let plain = db.create_conversation("común").await.unwrap();
    db.append_message(&plain.id, MessageRole::User, "queda")
        .await
        .unwrap();

    // Ejecuciones: vencidas, recientes, vivas, con un ayudante vivo y de un chat fijado.
    let old = run(&db, None, Some(plain.id.clone()), 10, Some(20)).await;
    let child = run(&db, Some(old.clone()), None, 10, Some(2_000)).await;
    let live = run(&db, None, None, 10, None).await;
    let parent = run(&db, None, None, 10, Some(20)).await;
    let helper = run(&db, Some(parent.clone()), None, 10, None).await;
    let kept = run(&db, None, Some(pinned.id.clone()), 10, Some(20)).await;

    raw(&dir)
        .execute_batch(&format!(
            "PRAGMA foreign_keys=ON;
             INSERT INTO tool_call VALUES('c1','p','i','1','t',1,'succeeded',10,20),
                ('c2','p','i','1','t',1,'succeeded',10,2000),('c3','p','i','1','t',1,'denied',10,NULL),
                ('c4','p','i','1','t',1,'running',10,NULL);
             INSERT INTO memory_item VALUES('m','fact','dato','algo','user',NULL,1,NULL);
             INSERT INTO task VALUES('t1',NULL,'r1','x','f','{old}',NULL),('t2','{chat}','r2','x','f','{old}',NULL),
                ('t3',NULL,'r3','x','f','{old}',NULL);
             INSERT INTO attempt(id,task_id,attempt_no,state,created_at,ended_at) VALUES
                ('a1','t1',1,'completed','{old}','{old}'),('a2','t2',1,'completed','{old}','{old}'),
                ('a3','t3',1,'running','{old}',NULL);",
            old = utc_from_secs(20),
            chat = pinned.id,
        ))
        .unwrap();
    workflow_runs(&dir);

    let preview = db.history_before(CUTOFF).await.unwrap();
    let expected = HistoryCount {
        tasks: 1,
        runs: 1,
        tool_calls: 2,
        workflow_runs: 1,
        reminders: 0,
    };
    assert_eq!(preview, expected);

    let (executor, _runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::clone(&db) as Arc<dyn TaskStore>,
        Arc::new(executor),
        TimeLimits::default(),
    );
    let mut purged = HistoryCount {
        tasks: service
            .purge_history_before(&utc_from_secs(CUTOFF))
            .await
            .unwrap()
            .len() as u64,
        ..HistoryCount::default()
    };
    // Lotes de a uno: igual se borra todo.
    loop {
        let batch = db.purge_runs_before(CUTOFF, 1).await.unwrap();
        if batch.is_empty() {
            break;
        }
        purged += batch;
    }
    assert_eq!(purged, preview);
    assert!(db.history_before(CUTOFF).await.unwrap().is_empty());

    for id in [&child, &live, &parent, &helper, &kept] {
        assert!(db.run(id.clone()).await.is_ok(), "{id} tenía que quedar");
    }
    assert_eq!(db.run(child).await.unwrap().parent_run_id, None);
    assert!(db.run(old.clone()).await.is_err());
    assert!(db.run_steps(old).await.unwrap().is_empty());
    assert_eq!(db.messages(&plain.id).await.unwrap().len(), 1);
    let raw = raw(&dir);
    assert_eq!(count(&raw, "SELECT COUNT(*) FROM memory_item"), 1);
    assert_eq!(
        count(&raw, "SELECT COUNT(*) FROM task WHERE id IN('t2','t3')"),
        2
    );
    assert_eq!(
        count(
            &raw,
            "SELECT COUNT(*) FROM workflow_run WHERE id IN('w2','w3','w4','w5')"
        ),
        4
    );
    assert_eq!(
        count(&raw, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
}

/// `w1` vencida; `w2` reciente; `w3` espera a la persona; `w4` vencida, pero `w5` la retoma.
fn workflow_runs(dir: &tempfile::TempDir) {
    let db = raw(dir);
    db.execute_batch(
        "INSERT INTO workflow(id,name,status,origin,current_version,created_at,updated_at)
           VALUES('w','w','approved','user',1,1,1);",
    )
    .unwrap();
    for (id, state, end, from) in [
        ("w1", "completed", Some(20), None),
        ("w2", "completed", Some(2_000), None),
        ("w3", "waiting_for_human", None, None),
        ("w4", "failed", Some(20), None),
        ("w5", "running", None, Some("w4")),
    ] {
        db.execute(
            "INSERT INTO workflow_run(id,workflow_id,version,hash,trigger_kind,state,inputs,trigger,output,started_at,ended_at,resumed_from)
             VALUES(?,'w',1,'h','manual',?,'{}','{}','{}',10,?,?)",
            rusqlite::params![id, state, end, from],
        )
        .unwrap();
    }
}

#[tokio::test]
async fn runs_from_before_the_usage_columns_keep_working() {
    let (db, dir) = open().await;
    let id = run(&db, None, None, 10, Some(20)).await;
    drop(db);
    raw(&dir)
        .execute_batch(include_str!("fixtures/remove_chat_memory.sql"))
        .unwrap();
    raw(&dir)
        .execute_batch(include_str!("fixtures/remove_chat_answers.sql"))
        .unwrap();
    raw(&dir)
        .execute_batch(include_str!("fixtures/remove_conversation_search.sql"))
        .unwrap();
    raw(&dir)
        .execute_batch(
            "DROP TABLE workflow_llm_charge; DROP INDEX task_by_creation;
             DROP TABLE message_usage; DROP TABLE run_limit;
             DROP INDEX agent_run_recent; DROP INDEX agent_run_parent;
             DROP INDEX tool_call_started; DROP INDEX workflow_run_started;
             ALTER TABLE agent_run DROP COLUMN provider; ALTER TABLE agent_run DROP COLUMN model;
             ALTER TABLE agent_run DROP COLUMN input_tokens; ALTER TABLE agent_run DROP COLUMN output_tokens;
             ALTER TABLE agent_run DROP COLUMN tokens_estimated;
             ALTER TABLE agent_run DROP COLUMN result_task; ALTER TABLE agent_run DROP COLUMN result_schema;
         ALTER TABLE agent_run DROP COLUMN result_report; ALTER TABLE agent DROP COLUMN temporary; ALTER TABLE agent DROP COLUMN profile_id; ALTER TABLE agent_run DROP COLUMN profile_id;
             ALTER TABLE agent_run DROP COLUMN reasoning;
             ALTER TABLE conversation DROP COLUMN project_id;
         DROP TABLE reminder;
             DROP TRIGGER conversation_activity_on_create; DROP TRIGGER conversation_activity_on_message;
             DROP INDEX conversation_activity_idx; ALTER TABLE conversation DROP COLUMN last_activity;
             ALTER TABLE agent_run DROP COLUMN root_source;
             ALTER TABLE agent_trigger DROP COLUMN pending_at;
             ALTER TABLE agent_trigger DROP COLUMN pending_until;
             ALTER TABLE agent_trigger DROP COLUMN pending_reason;
             ALTER TABLE agent_trigger DROP COLUMN last_skip_at;
             ALTER TABLE agent_trigger DROP COLUMN last_skip_reason;
             ALTER TABLE workflow_trigger_state DROP COLUMN pending_at;
             ALTER TABLE workflow_trigger_state DROP COLUMN pending_until;
             ALTER TABLE workflow_trigger_state DROP COLUMN pending_reason;
             ALTER TABLE workflow_trigger_state DROP COLUMN last_skip_at;
             ALTER TABLE workflow_trigger_state DROP COLUMN last_skip_reason;
             PRAGMA user_version=20;",
        )
        .unwrap();
    let db = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    let old = db.run(id).await.unwrap();
    assert_eq!((old.provider, old.input_tokens), (None, 0));
    assert!(!old.tokens_estimated);
    assert_eq!(db.run_limits().await.unwrap(), RunLimits::default());
}

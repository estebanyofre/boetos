use boetos_tasks::{
    ActivityReader, Attempt, AttemptState, ConversationRepository, MessageStatus, RepositoryError,
    SqliteRepository, Stage, StartTaskInput, Task, TaskRepository, TaskResult, Transition,
};
use rusqlite::Connection;

#[tokio::test]
async fn upgrading_from_32_links_only_identifiable_chat_answers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    drop(SqliteRepository::open(&path).await.unwrap());
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("fixtures/remove_chat_memory.sql"))
            .unwrap();
        db.execute_batch(include_str!("fixtures/remove_chat_answers.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO conversation(id,title,created_at) VALUES ('chat','Viejo','2026-01-01T00:00:00Z');
             INSERT INTO message(id,conversation_id,ordinal,role,content) VALUES
               ('ask','chat',1,'user','Una pregunta'),('answer','chat',2,'assistant','Una respuesta'),
               ('notice','chat',3,'assistant','Terminó una tarea');
             INSERT INTO message_usage VALUES ('answer','local','model',1,2,0);",
        ).unwrap();
    }
    let db = SqliteRepository::open(&path).await.unwrap();
    let messages = db.messages("chat").await.unwrap();
    assert!(
        messages
            .iter()
            .all(|message| message.status == MessageStatus::Complete)
    );
    assert_eq!(messages[1].reply_to.as_deref(), Some("ask"));
    assert_eq!(messages[2].reply_to, None);
    let context = db.answer_context("chat", 40).await.unwrap();
    assert_eq!(context.latest, Some(messages[1].clone()));
    assert_eq!(context.effects.len(), 1);
    assert!(!context.effects[0].confirmed);
}

#[tokio::test]
async fn upgrading_from_31_indexes_existing_chats_and_messages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    drop(SqliteRepository::open(&path).await.unwrap());
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("fixtures/remove_chat_memory.sql"))
            .unwrap();
        db.execute_batch(include_str!("fixtures/remove_chat_answers.sql"))
            .unwrap();
        db.execute_batch(include_str!("fixtures/remove_conversation_search.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO conversation (id,title,created_at) VALUES ('viejo','Clásico','2020-01-01T00:00:00Z');
             INSERT INTO message (id,conversation_id,ordinal,role,content)
             VALUES ('mensaje','viejo',1,'assistant','Antes de la migración');",
        ).unwrap();
    }
    let db = SqliteRepository::open(&path).await.unwrap();
    let title = db.search_conversations("clasico", 0, 10).await.unwrap();
    let messages = db.search_conversations("migracion", 0, 10).await.unwrap();
    assert_eq!(title.len(), 1);
    assert_eq!(title[0].conversation_id, "viejo");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].message_id.as_deref(), Some("mensaje"));
    assert_eq!(db.messages("viejo").await.unwrap()[0].created_at, None);
}

/// Devuelve `db` a las columnas de planificación de la versión 28 para probar la migración real.
fn remove_schedule_admission(db: &Connection) {
    db.execute_batch(include_str!("fixtures/remove_chat_memory.sql"))
        .unwrap();
    db.execute_batch(include_str!("fixtures/remove_chat_answers.sql"))
        .unwrap();
    db.execute_batch(include_str!("fixtures/remove_conversation_search.sql"))
        .unwrap();
    db.execute_batch(
        "DROP TABLE workflow_llm_charge;
         DROP INDEX task_by_creation;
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
         DROP INDEX reminder_pending;
         ALTER TABLE reminder DROP COLUMN claimed_at;
         ALTER TABLE reminder DROP COLUMN lost_at;
         CREATE INDEX reminder_pending ON reminder(at) WHERE fired_at IS NULL;
         PRAGMA user_version=28;",
    )
    .unwrap();
}

#[tokio::test]
async fn v5_catalog_survives_without_becoming_executable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let db = Connection::open(&path).unwrap();
        for sql in [
            include_str!("../migrations/0001_tasks.sql"),
            include_str!("../migrations/0002_metadata_preferences_messages.sql"),
            include_str!("../migrations/0003_feedback.sql"),
            include_str!("../migrations/0004_profiles_catalog.sql"),
            include_str!("../migrations/0005_delegation_stages.sql"),
        ] {
            db.execute_batch(sql).unwrap()
        }
        db.execute_batch("PRAGMA user_version=5;
            INSERT INTO profile VALUES('p','Perfil','temporary','local','modelo','medium','instrucciones',500,'2026');
            INSERT INTO catalog_item VALUES('s','Servidor','mcp_server','2.1',1);
            INSERT INTO catalog_assignment VALUES('p','s');").unwrap();
    }
    let _repo = SqliteRepository::open(&path).await.unwrap();
    let db = Connection::open(&path).unwrap();
    let row = db
        .query_row(
            "SELECT prompt,expires_at,version,read_only FROM catalog_assignment a
        JOIN profile p ON a.profile_id=p.id JOIN catalog_item i ON a.item_id=i.id
        WHERE p.id='p' AND i.id='s'",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(row, ("instrucciones".into(), 500, "2.1".into(), true));
    assert!(
        !db.prepare("SELECT 1 FROM mcp_server")
            .unwrap()
            .exists([])
            .unwrap()
    );
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}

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

/// La migración reconstruye el origen a más de un nivel y reconoce una delegación desde chat.
#[tokio::test]
async fn v27_run_lineage_is_backfilled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repo = SqliteRepository::open(&path).await.unwrap();
    repo.ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    drop(repo);
    {
        let old = Connection::open(&path).unwrap();
        remove_schedule_admission(&old);
        old.execute_batch(
            "ALTER TABLE agent_run DROP COLUMN root_source;
             PRAGMA user_version=27;
             INSERT INTO agent_run(id,agent_id,parent_run_id,source,goal,state,created_at)
               SELECT 'hook', id, NULL, 'hook', 'raíz', 'completed', 2 FROM agent;
             INSERT INTO agent_run(id,agent_id,parent_run_id,source,goal,state,created_at)
               SELECT 'child', id, 'hook', 'delegate', 'hija', 'completed', 3 FROM agent;
             INSERT INTO agent_run(id,agent_id,parent_run_id,source,goal,state,created_at)
               SELECT 'grandchild', id, 'child', 'delegate', 'nieta', 'failed', 4 FROM agent;
             INSERT INTO agent_run(id,agent_id,parent_run_id,source,goal,state,created_at)
               SELECT 'chat', id, NULL, 'delegate', 'chat', 'completed', 5 FROM agent;",
        )
        .unwrap();
    }
    let repo = SqliteRepository::open(&path).await.unwrap();
    for (id, source) in [("grandchild", "hook"), ("chat", "chat")] {
        assert_eq!(
            repo.run(id.into()).await.unwrap().root_source.as_str(),
            source
        );
    }
}

/// El cursor anterior queda intacto y no se inventan vencimientos observados al migrar.
#[tokio::test]
async fn v28_schedules_update_without_fabricating_pending_occurrences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repo = SqliteRepository::open(&path).await.unwrap();
    repo.ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    drop(repo);
    {
        let db = Connection::open(&path).unwrap();
        remove_schedule_admission(&db);
        db.execute_batch(
            "INSERT INTO agent_trigger(id,kind,name,agent_id,prompt,cron,enabled,approved,origin,created_at,next_run_at,last_run_at)
                 SELECT 's','schedule','plan',id,'p','* * * * *',1,1,'user',1,120,60 FROM agent;
             INSERT INTO workflow(id,name,status,origin,current_version,created_at,updated_at)
                 VALUES('w','plan','active','user',1,1,1);
             INSERT INTO workflow_trigger_state(workflow_id,trigger_id,version,next_fire_at,poll)
                 VALUES('w','t',1,120,'{}');",
        ).unwrap();
    }
    let repo = SqliteRepository::open(&path).await.unwrap();
    let agent = repo.triggers().await.unwrap().pop().unwrap();
    assert_eq!(
        (
            agent.last_run_at,
            agent.next_run_at,
            agent.pending_at,
            agent.last_skip_at
        ),
        (Some(60), Some(120), None, None)
    );
    use boetos_workflows::engine::scheduler::SchedulerStore;
    let state = repo.load_trigger("w", "t").await.unwrap().unwrap();
    assert_eq!(
        (state.next_fire_at, state.pending_at, state.last_skip_at),
        (Some(120), None, None)
    );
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
    assert_eq!(version, 36);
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
    assert_eq!(version, 36);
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
    assert_eq!(version, 36);
}

#[tokio::test]
async fn upgrading_a_version_4_database_keeps_its_history_and_delegation_stages() {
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
        old.execute_batch(include_str!("../migrations/0004_profiles_catalog.sql"))
            .unwrap();
        old.pragma_update(None, "user_version", 4).unwrap();
        old.execute_batch(
            "INSERT INTO task (id, request_id, objective, request_fingerprint, created_at)
                 VALUES ('t1', 'r1', 'Old objective', 'fp', '2026-01-01T00:00:00Z');
             INSERT INTO attempt (id, task_id, attempt_no, state, stage, model, input_tokens, created_at)
                 VALUES ('a1', 't1', 1, 'running', 'streaming', 'model-0', 7, '2026-01-01T00:00:00Z');
             INSERT INTO attempt (id, task_id, attempt_no, state, model, duration_ms, created_at, ended_at)
                 VALUES ('a2', 't1', 2, 'completed', 'model-9', 4200, '2026-01-01T00:00:00Z', '2026-01-01T00:00:04Z');
             INSERT INTO task_result (attempt_id, output_schema_version, summary, result_json, references_json, validation_json, omissions_json)
                 VALUES ('a2', 1, 'Old summary', '{}', '[]', '{}', '[]');
             INSERT INTO feedback (id, task_id, attempt_id, rating, created_at, updated_at)
                 VALUES ('f1', 't1', 'a2', 'up', '2026-01-01T00:00:05Z', '2026-01-01T00:00:05Z');
             INSERT INTO task_event (attempt_id, event_type, schema_version, state, stage, message_key, message_args_json, created_at)
                 VALUES ('a1', 'stage_changed', 1, 'running', 'streaming', 'task.streaming', '{}', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();

    // The live attempt survives the table rebuild verbatim, including its
    // stage and the metadata columns added after 0001.
    let task = store.get_task("t1").await.unwrap().unwrap();
    let running = attempt_by_number(&task, 1);
    assert_eq!(running.state, AttemptState::Running);
    assert_eq!(running.stage, Some(Stage::Streaming));
    assert_eq!(running.metadata.model.as_deref(), Some("model-0"));
    assert_eq!(running.metadata.input_tokens, Some(7));

    // The completed attempt proves the columns the rebuild could have lost:
    // 0002's duration_ms keeps its measured value, and the result survived the
    // DROP TABLE that rewrote the parent table they reference.
    let completed = attempt_by_number(&task, 2);
    assert_eq!(completed.state, AttemptState::Completed);
    assert_eq!(completed.metadata.duration_ms, Some(4200));
    let result = completed.result.as_ref().expect("el resultado completado");
    assert_eq!(result.output_schema_version, 1);
    assert_eq!(result.summary, "Old summary");

    // The rating still points at the rebuilt attempt row.
    use boetos_tasks::FeedbackRepository;
    let feedback = store.feedback_for_task("t1").await.unwrap();
    let rating = feedback
        .iter()
        .find(|rating| rating.attempt_id == completed.id)
        .expect("la valoración del intento completado");
    assert_eq!(rating.rating, boetos_tasks::FeedbackRating::Up);

    // The rebuilt CHECK accepts the delegation stages while running.
    for stage in [Stage::Planning, Stage::Delegating, Stage::Consolidating] {
        let event = store
            .transition("a1", Transition::Stage(stage))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.stage, Some(stage));
    }

    // The migration itself added no events: the cursor sits on the last stage
    // change, and the pre-migration event kept its sequence.
    let snapshot = store.snapshot().await.unwrap();
    assert_eq!(snapshot.tasks.len(), 1);
    assert_eq!(
        attempt_by_number(&snapshot.tasks[0], 1).stage,
        Some(Stage::Consolidating)
    );
    assert_eq!(snapshot.cursor, 4);

    // The rebuild left no dangling references behind.
    let check = Connection::open(&path).unwrap();
    let violated = check
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap();
    assert!(!violated, "PRAGMA foreign_key_check must return no rows");

    let version: u32 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 36);
}

/// Finds an attempt by its stable number instead of relying on list order.
fn attempt_by_number(task: &Task, number: u32) -> &Attempt {
    task.attempts
        .iter()
        .find(|attempt| attempt.number == number)
        .unwrap_or_else(|| panic!("attempt {number} is missing from the history"))
}

/// La 17 reconstruye runs y pasos: el historial tiene que sobrevivir.
#[tokio::test]
async fn upgrading_a_version_16_database_keeps_workflow_runs_and_steps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.pragma_update(None, "foreign_keys", false).unwrap();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        for file in &files[..16] {
            old.execute_batch(&std::fs::read_to_string(file).unwrap())
                .unwrap();
        }
        old.pragma_update(None, "user_version", 16).unwrap();
        old.execute_batch(
            "INSERT INTO workflow_run(id,workflow_id,version,hash,trigger_kind,state,inputs,trigger,output,started_at)
               VALUES('r','w',1,'h','manual','completed','{}','{}','null',5);
             INSERT INTO workflow_step(run_id,seq,path,node_id,node_type,attempt,state,input,output,ports,started_at,idempotency_key)
               VALUES('r',0,'n','n','const',1,'completed','{}','1','[]',5,'r:n:1');",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        // El run necesita su workflow para no quedar huérfano.
        old.execute_batch(
            "INSERT INTO workflow(id,name,status,origin,current_version,created_at,updated_at)
               VALUES('w','w','approved','user',1,1,1);",
        )
        .unwrap();
    }
    SqliteRepository::open(&path).await.unwrap();
    let db = Connection::open(&path).unwrap();
    let kept: (i64, i64) = db
        .query_row(
            "SELECT (SELECT count(*) FROM workflow_run), (SELECT count(*) FROM workflow_step)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(kept, (1, 1));
    db.execute_batch("UPDATE workflow_run SET state='waiting_for_human'; UPDATE workflow_step SET state='waiting';")
        .unwrap();
}

/// La 19 retira los trabajos de terminal: se van con sus automatizaciones, los proyectos
/// quedan y un workflow que escuchaba esos eventos se pausa en vez de borrarse.
#[tokio::test]
async fn upgrading_a_version_18_database_removes_cli_jobs_and_pauses_their_workflows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let old = Connection::open(&path).unwrap();
        old.pragma_update(None, "foreign_keys", false).unwrap();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        for file in &files[..18] {
            old.execute_batch(&std::fs::read_to_string(file).unwrap())
                .unwrap();
        }
        old.pragma_update(None, "user_version", 18).unwrap();
        old.execute_batch(
            "INSERT INTO project(id,name,path,created_at) VALUES('p','App','C:/app',1);
             INSERT INTO cli_job(id,project_id,tool,prompt,state,origin,created_at)
               VALUES('j','p','claude','x','running','user',1);
             INSERT INTO agent(id,name,role,system_prompt,created_at,updated_at)
               VALUES('a','Boetos','main','x',1,1);
             INSERT INTO agent_trigger(id,kind,name,agent_id,prompt,event,created_at)
               VALUES('t1','hook','cli','a','x','cli_failed',1),('t2','hook','run','a','x','run_failed',1);
             INSERT INTO agent_trigger(id,kind,name,agent_id,prompt,cron,created_at)
               VALUES('t3','schedule','diario','a','x','0 9 * * *',1);",
        )
        .unwrap();
        let hook = r#"{"triggers":[{"id":"h","type":"trigger.hook","params":{"event":"cli_finished"}}],"nodes":[]}"#;
        let wait = r#"{"triggers":[],"nodes":[{"id":"e","type":"flow.wait_for_event@1","params":{"event":"cli_stalled","timeout":"1m"}}]}"#;
        let other = r#"{"triggers":[{"id":"h","type":"trigger.hook","params":{"event":"run_failed"}}],"nodes":[{"id":"c","type":"data.set","params":{"event":"cli_failed"}}]}"#;
        for (id, status, current, versions) in [
            ("hook", "active", 1, vec![hook]),
            ("espera", "approved", 1, vec![wait]),
            ("borrador", "draft", 1, vec![hook]),
            ("ajeno", "active", 1, vec![other]),
            ("corregido", "active", 2, vec![hook, other]),
            ("roto", "active", 1, vec!["no es json"]),
        ] {
            old.execute(
                "INSERT INTO workflow(id,name,status,origin,current_version,created_at,updated_at)
                 VALUES(?1,?1,?2,'user',?3,1,1)",
                rusqlite::params![id, status, current],
            )
            .unwrap();
            for (index, definition) in versions.into_iter().enumerate() {
                old.execute(
                    "INSERT INTO workflow_version(workflow_id,version,definition,hash,author,created_at)
                     VALUES(?,?,?,'h','user',1)",
                    rusqlite::params![id, index + 1, definition],
                )
                .unwrap();
            }
        }
    }
    let repo = SqliteRepository::open(&path).await.unwrap();
    assert_eq!(repo.projects().await.unwrap()[0].name, "App");
    let db = Connection::open(&path).unwrap();
    let column = |sql: &str| -> Vec<String> {
        db.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert!(column("SELECT name FROM sqlite_master WHERE name='cli_job'").is_empty());
    assert_eq!(
        column("SELECT id FROM agent_trigger ORDER BY id"),
        ["t2", "t3"]
    );
    assert_eq!(
        column("SELECT id || ':' || status FROM workflow ORDER BY id"),
        [
            "ajeno:active",
            "borrador:draft",
            "corregido:active",
            "espera:paused",
            "hook:paused",
            "roto:active"
        ]
    );
}

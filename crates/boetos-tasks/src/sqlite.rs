use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior, params, types::Type,
};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::{
    ActivityEvent, ActivityReader, ActivitySnapshot, AnswerContext, AnswerStatus, Attempt,
    AttemptMetadata, CatalogItem, CatalogRepository, Conversation, ConversationDeletion,
    ConversationRepository, DeleteTasks, EventType, Feedback, FeedbackRepository, Message,
    MessageRole, MessageStatus, ModelOption, NewFeedback, Preferences, PreferencesPatch,
    PreferencesRepository, Profile, ProfileKind, ProfileRepository, Registration, RepositoryError,
    SCHEMA_VERSION, StartTaskInput, StartedTask, Task, TaskRepository, TaskResult, Transition,
    catalog::{CatalogError, validate_item},
    conversation::{ChatEffect, ConversationMatch, validate_title},
    domain::utc_now,
    profiles::{ProfileError, ensure_assignable_profile, validate},
    repository::{RetryBasis, fingerprint, retry_matches, storage, validate_request},
};

pub mod approval;
pub mod chat_memory;
pub mod gateway;
pub mod goals;
pub mod lessons;
pub mod limits;
pub mod memories;
pub mod orchestration;
pub mod projects;
mod reminders;
pub mod skills;
pub mod workflow_runs;
pub mod workflow_scheduler;
pub mod workflows;
use limits::STALE_TASKS;
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_tasks.sql"),
    include_str!("../migrations/0002_metadata_preferences_messages.sql"),
    include_str!("../migrations/0003_feedback.sql"),
    include_str!("../migrations/0004_profiles_catalog.sql"),
    include_str!("../migrations/0005_delegation_stages.sql"),
    include_str!("../migrations/0006_mcp.sql"),
    include_str!("../migrations/0007_skills.sql"),
    include_str!("../migrations/0008_orchestration.sql"),
    include_str!("../migrations/0009_projects.sql"),
    include_str!("../migrations/0010_memory.sql"),
    include_str!("../migrations/0011_conversation_pinned.sql"),
    include_str!("../migrations/0012_trigger_cron.sql"),
    include_str!("../migrations/0013_mcp_grant.sql"),
    include_str!("../migrations/0014_workflows.sql"),
    include_str!("../migrations/0015_workflow_runs.sql"),
    include_str!("../migrations/0016_workflow_scheduler.sql"),
    include_str!("../migrations/0017_workflow_human.sql"),
    include_str!("../migrations/0018_mcp_skills.sql"),
    include_str!("../migrations/0019_remove_cli_jobs.sql"),
    include_str!("../migrations/0020_approval_levels.sql"),
    include_str!("../migrations/0021_usage_and_limits.sql"),
    include_str!("../migrations/0022_agent_profile.sql"),
    include_str!("../migrations/0023_temporary_agent.sql"),
    include_str!("../migrations/0024_agent_result.sql"),
    include_str!("../migrations/0025_conversation_project.sql"),
    include_str!("../migrations/0026_reminder.sql"),
    include_str!("../migrations/0027_conversation_activity.sql"),
    include_str!("../migrations/0028_agent_run_root_source.sql"),
    include_str!("../migrations/0029_schedule_admission.sql"),
    include_str!("../migrations/0030_reminder_state.sql"),
    include_str!("../migrations/0031_activity_and_workflow_budget.sql"),
    include_str!("../migrations/0032_conversation_search.sql"),
    include_str!("../migrations/0033_chat_answers.sql"),
    include_str!("../migrations/0034_chat_memory.sql"),
    include_str!("../migrations/0035_chat_goals.sql"),
    include_str!("../migrations/0036_skill_lessons.sql"),
];
const ACTIVE_SQL: &str = "SELECT id FROM attempt WHERE state IN ('queued','running','cancelling')";
const ATTEMPTS_SQL: &str = "
    SELECT a.id, a.attempt_no, a.state, a.stage, a.error_code, a.created_at, a.ended_at,
           r.output_schema_version, r.summary, r.result_json, r.references_json,
           r.validation_json, r.omissions_json,
           a.provider_id, a.model, a.prompt_version, a.params_json,
           a.input_tokens, a.output_tokens, a.first_token_ms, a.duration_ms, a.task_id
    FROM attempt a LEFT JOIN task_result r ON r.attempt_id = a.id";

type Write = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

/// A file-backed WAL store. Compose one instance per profile in the single-instance host.
pub struct SqliteRepository {
    writer: mpsc::Sender<Write>,
    readers: Arc<Readers>,
}

struct Readers {
    path: PathBuf,
    slots: Arc<Semaphore>,
    idle: Mutex<Vec<Connection>>,
}

impl SqliteRepository {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let path = std::path::absolute(path.as_ref()).map_err(storage)?;
        let db_path = path.clone();
        let mut connection = tokio::task::spawn_blocking(move || {
            let mut connection = connect(&db_path, false)?;
            let mode: String = connection
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .map_err(storage)?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(storage("SQLite could not enable WAL"));
            }
            connection
                .pragma_update(None, "synchronous", "NORMAL")
                .map_err(storage)?;
            migrate(&mut connection)?;
            // El host de instancia única nunca reanuda una acción de resultado incierto.
            connection
                .execute(
                    "UPDATE tool_call SET state='interrupted',finished_at=unixepoch()
                 WHERE state IN ('pending','running')",
                    [],
                )
                .map_err(storage)?;
            Ok(connection)
        })
        .await
        .map_err(storage)??;

        let (writer, mut inbox) = mpsc::channel::<Write>(32);
        std::thread::Builder::new()
            .name("boetos-sqlite-writer".into())
            .spawn(move || {
                while let Some(write) = inbox.blocking_recv() {
                    write(&mut connection);
                }
            })
            .map_err(storage)?;
        let readers = Arc::new(Readers {
            path,
            slots: Arc::new(Semaphore::new(2)),
            idle: Mutex::new(Vec::new()),
        });
        Ok(Self { writer, readers })
    }

    async fn write<T: Send + 'static>(
        &self,
        change: impl FnOnce(&Connection) -> Result<T, RepositoryError> + Send + 'static,
    ) -> Result<T, RepositoryError> {
        let (reply, result) = oneshot::channel();
        self.writer
            .send(Box::new(move |connection| {
                let outcome = (|| {
                    let tx = connection
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(storage)?;
                    let value = change(&tx)?;
                    tx.commit().map_err(storage)?;
                    Ok(value)
                })();
                let _ = reply.send(outcome);
            }))
            .await
            .map_err(storage)?;
        result.await.map_err(storage)?
    }

    async fn read<T: Send + 'static>(
        &self,
        query: impl FnOnce(&Connection) -> Result<T, RepositoryError> + Send + 'static,
    ) -> Result<T, RepositoryError> {
        let readers = Arc::clone(&self.readers);
        let permit = Arc::clone(&readers.slots)
            .acquire_owned()
            .await
            .map_err(storage)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let idle = readers.idle.lock().map_err(storage)?.pop();
            let mut connection = match idle {
                Some(connection) => connection,
                None => connect(&readers.path, true)?,
            };
            let value = (|| {
                let tx = connection.transaction().map_err(storage)?;
                let value = query(&tx)?;
                tx.commit().map_err(storage)?;
                Ok(value)
            })();
            readers.idle.lock().map_err(storage)?.push(connection);
            value
        })
        .await
        .map_err(storage)?
    }
}

fn connect(path: &Path, read_only: bool) -> Result<Connection, RepositoryError> {
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    };
    let connection = Connection::open_with_flags(path, flags).map_err(storage)?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .map_err(storage)?;
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(storage)?;
    Ok(connection)
}

/// Prepara el escritor antes de admitir tareas. Solo suspende las claves
/// foráneas en esta conexión si hay que reconstruir `attempt` en la versión 5.
/// Un error al migrar o restaurar la protección impide iniciar el escritor.
fn migrate(connection: &mut Connection) -> Result<(), RepositoryError> {
    let current: usize = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(storage)?;
    if current == MIGRATIONS.len() {
        return Ok(());
    }
    if current >= 5 {
        return apply_migrations(connection);
    }
    // Rebuilding a parent table (0005) requires foreign keys off: with them on,
    // the implicit DELETE of DROP TABLE would cascade into child rows. The
    // pragma is a no-op inside a transaction, so it is toggled around the whole
    // batch; referential integrity is verified with foreign_key_check before
    // committing, and enforcement is restored even if a migration fails.
    connection
        .pragma_update(None, "foreign_keys", false)
        .map_err(storage)?;
    let outcome = apply_migrations(connection);
    let restored = connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(storage);
    outcome.and(restored)
}

/// Vuelve a comprobar la versión bajo bloqueo y aplica cambios en una
/// transacción. Una referencia huérfana revierte el lote completo.
fn apply_migrations(connection: &mut Connection) -> Result<(), RepositoryError> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage)?;
    let current: usize = tx
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(storage)?;
    if current > MIGRATIONS.len() {
        return Err(storage(format!(
            "unsupported SQLite schema version {current}"
        )));
    }
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(current) {
        tx.execute_batch(migration).map_err(storage)?;
        tx.pragma_update(None, "user_version", index + 1)
            .map_err(storage)?;
    }
    let violated = tx
        .prepare("PRAGMA foreign_key_check")
        .map_err(storage)?
        .exists([])
        .map_err(storage)?;
    if violated {
        return Err(storage("a migration left dangling foreign keys"));
    }
    tx.commit().map_err(storage)
}

fn ensure_idle(connection: &Connection) -> Result<(), RepositoryError> {
    if connection
        .prepare_cached(ACTIVE_SQL)
        .map_err(storage)?
        .exists([])
        .map_err(storage)?
    {
        return Err(RepositoryError::Busy);
    }
    Ok(())
}

fn insert_attempt(
    connection: &Connection,
    task_id: String,
    number: u32,
) -> Result<Registration, RepositoryError> {
    let attempt = Attempt::queued(number);
    connection.prepare_cached(
        "INSERT INTO attempt (id, task_id, attempt_no, state, created_at) VALUES (?, ?, ?, 'queued', ?)",
    ).map_err(storage)?.execute(params![attempt.id, task_id, number, attempt.created_at]).map_err(storage)?;
    let event = insert_event(
        connection,
        ActivityEvent::new(&task_id, &attempt, EventType::StateChanged),
    )?;
    let ids = StartedTask {
        task_id,
        attempt_id: attempt.id,
    };
    Ok(Registration {
        ids,
        event: Some(event),
    })
}

fn insert_event(
    connection: &Connection,
    mut event: ActivityEvent,
) -> Result<ActivityEvent, RepositoryError> {
    event.seq = connection.prepare_cached(
        "INSERT INTO task_event
            (attempt_id, event_type, schema_version, state, stage, message_key, message_args_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING seq",
    ).map_err(storage)?.query_row(params![
        event.attempt_id, enum_text(event.event_type)?, event.schema_version, enum_text(event.state)?,
        event.stage.map(enum_text).transpose()?, event.message_key,
        event.message_args.to_string(), event.created_at,
    ], |row| row.get(0)).map_err(storage)?;
    Ok(event)
}

/// Merges the provided fields of `metadata` (sanitized) into the attempt row.
fn write_metadata(
    connection: &Connection,
    attempt_id: &str,
    metadata: &AttemptMetadata,
) -> Result<(), RepositoryError> {
    let metadata = metadata.sanitized();
    connection
        .prepare_cached(
            "UPDATE attempt SET
                provider_id = COALESCE(?, provider_id), model = COALESCE(?, model),
                prompt_version = COALESCE(?, prompt_version), params_json = COALESCE(?, params_json),
                input_tokens = COALESCE(?, input_tokens), output_tokens = COALESCE(?, output_tokens),
                first_token_ms = COALESCE(?, first_token_ms), duration_ms = COALESCE(?, duration_ms)
             WHERE id = ?",
        )
        .map_err(storage)?
        .execute(params![
            metadata.provider_id,
            metadata.model,
            metadata.prompt_version,
            metadata.params.map(|params| params.to_string()),
            metadata.input_tokens,
            metadata.output_tokens,
            metadata.first_token_ms,
            metadata.duration_ms,
            attempt_id,
        ])
        .map_err(storage)?;
    Ok(())
}

fn apply_transition(
    connection: &Connection,
    attempt_id: &str,
    change: Transition,
    metadata: &AttemptMetadata,
) -> Result<Option<ActivityEvent>, RepositoryError> {
    let query = format!("{ATTEMPTS_SQL} WHERE a.id = ?");
    let mut attempt = connection
        .prepare_cached(&query)
        .map_err(storage)?
        .query_row([attempt_id], read_attempt)
        .optional()
        .map_err(storage)?
        .ok_or(RepositoryError::NotFound)?;
    let expected_state = enum_text(attempt.state)?;
    let Some(kind) = attempt.apply(change) else {
        return Ok(None);
    };
    let task_id: String = connection
        .prepare_cached(
            "UPDATE attempt SET state = ?, stage = ?, error_code = ?, ended_at = ?
         WHERE id = ? AND state = ? RETURNING task_id",
        )
        .map_err(storage)?
        .query_row(
            params![
                enum_text(attempt.state)?,
                attempt.stage.map(enum_text).transpose()?,
                attempt.error_code.map(enum_text).transpose()?,
                attempt.ended_at,
                attempt_id,
                expected_state,
            ],
            |row| row.get(0),
        )
        .map_err(storage)?;
    write_metadata(connection, attempt_id, metadata)?;
    if let Some(result) = &attempt.result {
        connection.prepare_cached(
            "INSERT INTO task_result
             (attempt_id, output_schema_version, summary, result_json, references_json, validation_json, omissions_json)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        ).map_err(storage)?.execute(params![
            attempt_id, result.output_schema_version, result.summary, result.result.to_string(),
            result.references.to_string(), result.validation.to_string(), result.omissions.to_string(),
        ]).map_err(storage)?;
    }
    insert_event(connection, ActivityEvent::new(&task_id, &attempt, kind)).map(Some)
}

fn enum_text(value: impl Serialize) -> Result<String, RepositoryError> {
    match serde_json::to_value(value).map_err(storage)? {
        serde_json::Value::String(value) => Ok(value),
        _ => Err(storage("database enum does not serialize to text")),
    }
}

fn from_enum_text<T: DeserializeOwned>(value: String, index: usize) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
    })
}

fn read_optional_enum<T: DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|value| from_enum_text(value, index))
        .transpose()
}

fn read_json<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let value: String = row.get(index)?;
    serde_json::from_str(&value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
    })
}

fn read_attempt(row: &Row<'_>) -> rusqlite::Result<Attempt> {
    let result = match row.get::<_, Option<u16>>(7)? {
        Some(version) => Some(TaskResult {
            output_schema_version: version,
            summary: row.get(8)?,
            result: read_json(row, 9)?,
            references: read_json(row, 10)?,
            validation: read_json(row, 11)?,
            omissions: read_json(row, 12)?,
        }),
        None => None,
    };
    Ok(Attempt {
        id: row.get(0)?,
        number: row.get(1)?,
        state: from_enum_text(row.get(2)?, 2)?,
        stage: read_optional_enum(row, 3)?,
        error_code: read_optional_enum(row, 4)?,
        created_at: row.get(5)?,
        ended_at: row.get(6)?,
        result,
        metadata: AttemptMetadata {
            provider_id: row.get(13)?,
            model: row.get(14)?,
            prompt_version: row.get(15)?,
            params: row
                .get::<_, Option<String>>(16)?
                .map(|json| {
                    serde_json::from_str(&json).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(16, Type::Text, Box::new(error))
                    })
                })
                .transpose()?,
            input_tokens: row.get(17)?,
            output_tokens: row.get(18)?,
            first_token_ms: row.get(19)?,
            duration_ms: row.get(20)?,
        },
    })
}

fn task_header(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        objective: row.get(1)?,
        created_at: row.get(2)?,
        attempts: Vec::new(),
    })
}

fn read_attempts(connection: &Connection, task: &mut Task) -> Result<(), RepositoryError> {
    let query = format!("{ATTEMPTS_SQL} WHERE a.task_id = ? ORDER BY a.attempt_no");
    task.attempts = connection
        .prepare_cached(&query)
        .map_err(storage)?
        .query_map([&task.id], read_attempt)
        .map_err(storage)?
        .collect::<rusqlite::Result<_>>()
        .map_err(storage)?;
    Ok(())
}

#[async_trait]
impl TaskRepository for SqliteRepository {
    async fn register(
        &self,
        request_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError> {
        validate_request(request_id, input)?;
        let fingerprint = fingerprint(input)?;
        let request_id = request_id.to_owned();
        let objective = input.objective.clone();
        let retry_key = input.retry_key.clone();
        self.write(move |connection| {
            let existing = connection.prepare_cached(
                "SELECT t.id, a.id, t.request_fingerprint
                 FROM task t JOIN attempt a ON a.task_id = t.id
                 WHERE t.request_id = ? AND a.attempt_no = 1",
            ).map_err(storage)?.query_row([&request_id], |row| {
                let ids = StartedTask { task_id: row.get(0)?, attempt_id: row.get(1)? };
                Ok((ids, row.get::<_, String>(2)?))
            }).optional().map_err(storage)?;
            if let Some((ids, previous)) = existing {
                if fingerprint != previous {
                    return Err(RepositoryError::RequestConflict);
                }
                return Ok(Registration { ids, event: None });
            }
            ensure_idle(connection)?;
            let task_id = uuid::Uuid::new_v4().to_string();
            connection.prepare_cached(
                "INSERT INTO task (id, request_id, objective, request_fingerprint, retry_key, created_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
            ).map_err(storage)?.execute(params![task_id, request_id, objective, fingerprint, retry_key, utc_now()]).map_err(storage)?;
            insert_attempt(connection, task_id, 1)
        }).await
    }

    async fn retry(
        &self,
        task_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError> {
        let fingerprint = fingerprint(input)?;
        let task_id = task_id.to_owned();
        let input = input.clone();
        self.write(move |connection| {
            let (previous, objective, retry_key, number) = connection
                .prepare_cached(
                    "SELECT t.request_fingerprint, t.objective, t.retry_key, a.attempt_no
                 FROM task t JOIN attempt a ON a.task_id = t.id
                 WHERE t.id = ? ORDER BY a.attempt_no DESC LIMIT 1",
                )
                .map_err(storage)?
                .query_row([&task_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, u32>(3)?,
                    ))
                })
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)?;
            let basis = RetryBasis {
                fingerprint: &previous,
                objective: &objective,
                retry_key: retry_key.as_deref(),
            };
            if !retry_matches(&basis, &input, &fingerprint) {
                return Err(RepositoryError::RetryInputMismatch);
            }
            ensure_idle(connection)?;
            let number = number
                .checked_add(1)
                .ok_or_else(|| storage("too many attempts"))?;
            insert_attempt(connection, task_id, number)
        })
        .await
    }

    async fn transition(
        &self,
        attempt_id: &str,
        change: Transition,
    ) -> Result<Option<ActivityEvent>, RepositoryError> {
        self.transition_with_metadata(attempt_id, change, &AttemptMetadata::default())
            .await
    }

    async fn record_metadata(
        &self,
        attempt_id: &str,
        metadata: &AttemptMetadata,
    ) -> Result<(), RepositoryError> {
        let attempt_id = attempt_id.to_owned();
        let metadata = metadata.clone();
        self.write(move |connection| {
            let state: String = connection
                .prepare_cached("SELECT state FROM attempt WHERE id = ?")
                .map_err(storage)?
                .query_row([&attempt_id], |row| row.get(0))
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)?;
            if matches!(state.as_str(), "queued" | "running" | "cancelling") {
                write_metadata(connection, &attempt_id, &metadata)?;
            }
            Ok(())
        })
        .await
    }

    async fn transition_with_metadata(
        &self,
        attempt_id: &str,
        change: Transition,
        metadata: &AttemptMetadata,
    ) -> Result<Option<ActivityEvent>, RepositoryError> {
        let attempt_id = attempt_id.to_owned();
        let metadata = metadata.clone();
        self.write(move |connection| apply_transition(connection, &attempt_id, change, &metadata))
            .await
    }

    async fn purge_history_before(
        &self,
        cutoff: &str,
        limit: u32,
    ) -> Result<Vec<ActivityEvent>, RepositoryError> {
        let cutoff = cutoff.to_owned();
        // One write() call: each batch is a single transaction.
        self.write(move |connection| {
            let stale: Vec<String> = connection
                .prepare_cached(&format!("SELECT t.id {STALE_TASKS} ORDER BY t.id LIMIT ?2"))
                .map_err(storage)?
                .query_map(params![cutoff, limit], |row| row.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            let mut events = Vec::with_capacity(stale.len());
            for task_id in stale {
                events.push(delete_task_in(connection, &task_id)?);
            }
            Ok(events)
        })
        .await
    }

    async fn recover(&self) -> Result<Vec<ActivityEvent>, RepositoryError> {
        self.write(|connection| {
            let active: Vec<String> = connection
                .prepare_cached(ACTIVE_SQL)
                .map_err(storage)?
                .query_map([], |row| row.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            let mut events = Vec::with_capacity(active.len());
            for id in active {
                if let Some(event) = apply_transition(
                    connection,
                    &id,
                    Transition::Interrupt,
                    &AttemptMetadata::default(),
                )? {
                    events.push(event);
                }
            }
            Ok(events)
        })
        .await
    }

    async fn delete_task(&self, task_id: &str) -> Result<ActivityEvent, RepositoryError> {
        let task_id = task_id.to_owned();
        self.write(move |connection| delete_task_in(connection, &task_id))
            .await
    }
}

/// Fails with `Busy` unless the task's latest attempt is terminal.
fn ensure_deletable(connection: &Connection, task_id: &str) -> Result<Attempt, RepositoryError> {
    let query = format!("{ATTEMPTS_SQL} WHERE a.task_id = ? ORDER BY a.attempt_no DESC LIMIT 1");
    let attempt = connection
        .prepare_cached(&query)
        .map_err(storage)?
        .query_row([task_id], read_attempt)
        .optional()
        .map_err(storage)?
        .ok_or(RepositoryError::NotFound)?;
    if attempt.state.is_terminal() {
        Ok(attempt)
    } else {
        Err(RepositoryError::Busy)
    }
}

fn delete_task_in(
    connection: &Connection,
    task_id: &str,
) -> Result<ActivityEvent, RepositoryError> {
    let attempt = ensure_deletable(connection, task_id)?;
    // The cascade removes the tombstone as well. AUTOINCREMENT reserves its cursor
    // durably so a snapshot taken after deletion can still cover the published event.
    let event = insert_event(
        connection,
        ActivityEvent::new(task_id, &attempt, EventType::TaskDeleted),
    )?;
    connection
        .prepare_cached("DELETE FROM task WHERE id = ?")
        .map_err(storage)?
        .execute([task_id])
        .map_err(storage)?;
    Ok(event)
}

fn require_conversation(connection: &Connection, id: &str) -> Result<(), RepositoryError> {
    let exists = connection
        .prepare_cached("SELECT 1 FROM conversation WHERE id = ?")
        .map_err(storage)?
        .exists([id])
        .map_err(storage)?;
    if exists {
        Ok(())
    } else {
        Err(RepositoryError::NotFound)
    }
}

/// El mismo texto y la misma cantidad de imágenes.
fn same_message(a: &str, b: &str) -> bool {
    let (a, b) = (crate::split_images(a), crate::split_images(b));
    a.0 == b.0 && a.1.len() == b.1.len()
}

/// Lee la proyección común de mensajes, incluyendo estado y vínculo de la respuesta.
fn read_message(row: &Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        ordinal: row.get(2)?,
        role: from_enum_text(row.get(3)?, 3)?,
        content: row.get(4)?,
        created_at: row.get(5)?,
        status: from_enum_text(row.get(6)?, 6)?,
        reply_to: row.get(7)?,
        error_code: row.get(8)?,
    })
}

#[async_trait]
impl PreferencesRepository for SqliteRepository {
    async fn load(&self) -> Result<Preferences, RepositoryError> {
        self.read(|connection| {
            let rows: Vec<(String, String)> = connection
                .prepare_cached("SELECT key, value_json FROM preference")
                .map_err(storage)?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            Ok(Preferences::from_rows(
                rows.iter().map(|(key, json)| (key.as_str(), json.as_str())),
            ))
        })
        .await
    }

    async fn update(&self, patch: &PreferencesPatch) -> Result<Preferences, RepositoryError> {
        patch.validate()?;
        let patch = patch.clone();
        self.write(move |connection| {
            let mut statement = connection
                .prepare_cached(
                    "INSERT INTO preference (key, value_json) VALUES (?, ?)
                     ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
                )
                .map_err(storage)?;
            if let Some(language) = &patch.language {
                statement
                    .execute(params![
                        "language",
                        serde_json::Value::from(language.trim()).to_string()
                    ])
                    .map_err(storage)?;
            }
            for (key, value) in [
                ("provider", &patch.provider),
                ("shell", &patch.shell),
                ("retention", &patch.retention),
                ("chat", &patch.chat),
            ] {
                if let Some(value) = value {
                    statement
                        .execute(params![key, value.to_string()])
                        .map_err(storage)?;
                }
            }
            let rows: Vec<(String, String)> = connection
                .prepare_cached("SELECT key, value_json FROM preference")
                .map_err(storage)?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            Ok(Preferences::from_rows(
                rows.iter().map(|(key, json)| (key.as_str(), json.as_str())),
            ))
        })
        .await
    }
}

const CONVERSATION_SQL: &str =
    "SELECT id, title, created_at, pinned, approval, project_id FROM conversation";

fn read_conversation(row: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at: row.get(2)?,
        pinned: row.get(3)?,
        approval: approval::read_level(row, 4)?,
        project_id: row.get(5)?,
    })
}

/// Una conversación por id; `NotFound` si no existe.
fn conversation(connection: &Connection, id: &str) -> Result<Conversation, RepositoryError> {
    connection
        .prepare_cached(&format!("{CONVERSATION_SQL} WHERE id = ?"))
        .map_err(storage)?
        .query_row([id], read_conversation)
        .optional()
        .map_err(storage)?
        .ok_or(RepositoryError::NotFound)
}

/// Acepta ausencia de proyecto; devuelve `NotFound` si el id elegido no existe.
fn require_project(connection: &Connection, project: Option<&str>) -> Result<(), RepositoryError> {
    if let Some(project) = project {
        let known: bool = connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM project WHERE id = ?)")
            .map_err(storage)?
            .query_row([project], |row| row.get(0))
            .map_err(storage)?;
        if !known {
            return Err(RepositoryError::NotFound);
        }
    }
    Ok(())
}

/// Inserta el mensaje con el próximo ordinal. Para una respuesta, `answer` trae el id
/// de la pregunta y el estado terminal; propaga errores de escritura.
fn insert_message(
    connection: &Connection,
    message_id: &str,
    chat: &str,
    role: MessageRole,
    content: &str,
    answer: Option<(&str, AnswerStatus<'_>)>,
) -> Result<Message, RepositoryError> {
    let (reply_to, status, error) = match answer {
        None => (None, MessageStatus::Complete, None),
        Some((id, AnswerStatus::Complete)) => (Some(id), MessageStatus::Complete, None),
        Some((id, AnswerStatus::Stopped)) => (Some(id), MessageStatus::Stopped, None),
        Some((id, AnswerStatus::Failed(code))) => (Some(id), MessageStatus::Failed, Some(code)),
    };
    // Single writer plus the UNIQUE(conversation_id, ordinal) key keeps ordinals gapless.
    connection
        .prepare_cached(
            "INSERT INTO message (id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code)
             SELECT ?, ?, COALESCE(MAX(ordinal), 0) + 1, ?, ?, ?, ?, ?, ?
             FROM message WHERE conversation_id = ?
             RETURNING id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code",
        )
        .map_err(storage)?
        .query_row(
            params![message_id, chat, enum_text(role)?, content, utc_now(), enum_text(status)?, reply_to, error, chat],
            read_message,
        )
        .map_err(storage)
}

impl SqliteRepository {
    /// Lee la última pregunta y su versión más reciente, con hasta `limit` mensajes
    /// anteriores. De cada respuesta versionada conserva la última completa, o la
    /// última incompleta si no hay completa. Incluye efectos de todos los intentos
    /// de la última pregunta. Sin pregunta da `InvalidInput`; sin chat, `NotFound`.
    pub async fn answer_context(
        &self,
        chat: &str,
        limit: usize,
    ) -> Result<AnswerContext, RepositoryError> {
        let chat = chat.to_owned();
        self.read(move |connection| {
            require_conversation(connection, &chat)?;
            let question = connection
                .prepare_cached(
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code
                     FROM message WHERE conversation_id = ? AND role = 'user' ORDER BY ordinal DESC LIMIT 1",
                )
                .map_err(storage)?
                .query_row([&chat], read_message)
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::InvalidInput)?;
            let latest = connection
                .prepare_cached(
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code
                     FROM message WHERE reply_to = ? ORDER BY ordinal DESC LIMIT 1",
                )
                .map_err(storage)?
                .query_row([&question.id], read_message)
                .optional()
                .map_err(storage)?;
            let mut history: Vec<_> = connection
                .prepare_cached(
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code
                     FROM message AS m
                     WHERE conversation_id = ?1 AND ordinal < ?2 AND role != 'system'
                       AND (reply_to IS NULL OR ordinal = (
                           SELECT ordinal FROM message
                           WHERE reply_to = m.reply_to AND ordinal < ?2
                           ORDER BY (status = 'complete') DESC, ordinal DESC LIMIT 1
                       ))
                     ORDER BY ordinal DESC LIMIT ?3",
                )
                .map_err(storage)?
                .query_map(params![chat, question.ordinal, limit], read_message)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            history.reverse();
            let effects = connection
                .prepare_cached(
                    "SELECT action, state = 'complete'
                     FROM chat_answer_effect WHERE question_id = ? AND state != 'pending'
                     GROUP BY action, state ORDER BY MIN(rowid)",
                )
                .map_err(storage)?
                .query_map([&question.id], |row| Ok(ChatEffect { action: row.get(0)?, confirmed: row.get(1)? }))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            Ok(AnswerContext { question, latest, history, effects })
        })
        .await
    }

    /// Persiste el posible efecto `id` antes de despachar `action`. Para un reintento
    /// (`repeating`), devuelve `false` sin insertar si otro intento ya pudo actuar.
    /// Un error de SQLite impide despachar.
    pub async fn begin_chat_effect(
        &self,
        question: &str,
        attempt: &str,
        id: &str,
        action: &str,
        repeating: bool,
    ) -> Result<bool, RepositoryError> {
        let (question, attempt, id, action) = (
            question.to_owned(),
            attempt.to_owned(),
            id.to_owned(),
            action.to_owned(),
        );
        self.write(move |connection| {
            connection
                .execute(
                    "INSERT INTO chat_answer_effect
                 SELECT ?1, ?2, ?3, ?4, 'possible'
                 WHERE NOT ?5 OR NOT EXISTS (
                     SELECT 1 FROM chat_answer_effect
                     WHERE question_id = ?2 AND attempt_id != ?3 AND state != 'pending'
                 )",
                    params![id, question, attempt, action, repeating],
                )
                .map(|count| count == 1)
                .map_err(storage)
        })
        .await
    }

    /// Registra `card` para una acción que necesita aprobación. `replace` retira
    /// un posible efecto provisional solo si se sabe que pedir permiso no hizo cambios.
    /// Cualquier error revierte las dos operaciones.
    pub async fn register_chat_effect_card(
        &self,
        question: &str,
        attempt: &str,
        card: &str,
        action: &str,
        replace: Option<String>,
    ) -> Result<(), RepositoryError> {
        let (question, attempt, card, action) = (
            question.to_owned(),
            attempt.to_owned(),
            card.to_owned(),
            action.to_owned(),
        );
        self.write(move |connection| {
            connection
                .execute(
                    "INSERT INTO chat_answer_effect VALUES (?, ?, ?, ?, 'pending')",
                    params![card, question, attempt, action],
                )
                .map_err(storage)?;
            if let Some(id) = replace {
                connection
                    .execute("DELETE FROM chat_answer_effect WHERE id = ?", [id])
                    .map_err(storage)?;
            }
            Ok(())
        })
        .await
    }

    /// Marca que se va a aplicar una tarjeta de efecto en `chat`, antes del despacho.
    /// `false` significa que esa tarjeta no corresponde a un efecto rastreado.
    pub async fn begin_chat_card(&self, chat: &str, card: &str) -> Result<bool, RepositoryError> {
        let (chat, card) = (chat.to_owned(), card.to_owned());
        self.write(move |connection| {
            connection
                .execute(
                    "UPDATE chat_answer_effect SET state = 'possible'
                 WHERE id = ? AND state = 'pending' AND EXISTS (
                     SELECT 1 FROM message WHERE id = chat_answer_effect.question_id AND conversation_id = ?
                 )",
                    params![card, chat],
                )
                .map(|count| count == 1)
                .map_err(storage)
        })
        .await
    }

    /// Confirma `id` después de un despacho exitoso. Si falla, el posible efecto anterior subsiste.
    pub async fn finish_chat_effect(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |connection| {
            connection.execute(
                "UPDATE chat_answer_effect SET state = 'complete' WHERE id = ? AND state = 'possible'",
                [id],
            ).map_err(storage)?;
            Ok(())
        }).await
    }

    /// Agrega una versión para `question`, un mensaje de usuario de `chat`. Propaga
    /// `NotFound` si la pregunta o el chat se borraron; guarda también parciales vacíos.
    pub async fn append_chat_answer(
        &self,
        chat: &str,
        question: &str,
        text: String,
        status: AnswerStatus<'static>,
    ) -> Result<Message, RepositoryError> {
        let (chat, question) = (chat.to_owned(), question.to_owned());
        self.write(move |connection| {
            let found = connection
                .prepare_cached(
                    "SELECT 1 FROM message WHERE id = ? AND conversation_id = ? AND role = 'user'",
                )
                .map_err(storage)?
                .exists(params![question, chat])
                .map_err(storage)?;
            if !found {
                return Err(RepositoryError::NotFound);
            }
            insert_message(
                connection,
                &uuid::Uuid::new_v4().to_string(),
                &chat,
                MessageRole::Assistant,
                &text,
                Some((&question, status)),
            )
        })
        .await
    }

    /// Crea un chat con nivel y proyecto explícitos en una sola transacción.
    /// Devuelve el chat y si el nivel difiere del predeterminado. No inserta nada si el
    /// proyecto no existe (`NotFound`), el título no es válido o falla la persistencia.
    pub async fn create_configured_conversation(
        &self,
        title: &str,
        approval: crate::ApprovalLevel,
        project_id: Option<String>,
    ) -> Result<(Conversation, bool), RepositoryError> {
        let (id, title) = (uuid::Uuid::new_v4().to_string(), validate_title(title)?);
        self.write(move |connection| {
            require_project(connection, project_id.as_deref())?;
            let changed = connection
                .query_row(
                    "SELECT level != ? FROM approval_default",
                    [approval.as_str()],
                    |row| row.get(0),
                )
                .map_err(storage)?;
            connection
                .prepare_cached(
                    "INSERT INTO conversation (id, title, created_at, approval, project_id)
                     VALUES (?, ?, ?, ?, ?)",
                )
                .map_err(storage)?
                .execute(params![id, title, utc_now(), approval.as_str(), project_id])
                .map_err(storage)?;
            Ok((conversation(connection, &id)?, changed))
        })
        .await
    }

    /// Guarda un mensaje remoto con un id ya separado por dispositivo. Si el mismo id
    /// ya se guardó con este chat y texto, devuelve ese mensaje con `false` en vez de insertar.
    /// Un id reusado para otro mensaje da `RequestConflict`; un chat ausente, `NotFound`.
    pub async fn append_phone_message(
        &self,
        chat: &str,
        message_id: String,
        text: &str,
    ) -> Result<(Message, bool), RepositoryError> {
        let (chat, text) = (chat.to_owned(), text.to_owned());
        self.write(move |connection| {
            require_conversation(connection, &chat)?;
            let existing = connection
                .prepare_cached(
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code FROM message WHERE id = ?",
                )
                .map_err(storage)?
                .query_row([&message_id], read_message)
                .optional()
                .map_err(storage)?;
            if let Some(message) = existing {
                if message.conversation_id != chat
                    || message.role != MessageRole::User
                    // Un reintento guarda otra vez sus imágenes, con otros nombres.
                    || !same_message(&message.content, &text)
                {
                    return Err(RepositoryError::RequestConflict);
                }
                return Ok((message, false));
            }
            insert_message(connection, &message_id, &chat, MessageRole::User, &text, None)
                .map(|message| (message, true))
        })
        .await
    }

    /// Hasta `limit` chats por actividad descendente (los que no tienen mensajes, por creación).
    /// `after` es el límite exclusivo (actividad, creación, id) de la página previa.
    /// Devuelve el chat y su actividad; propaga fallos de almacenamiento.
    pub async fn conversations_by_activity(
        &self,
        after: Option<(i64, String, String)>,
        limit: usize,
    ) -> Result<Vec<(Conversation, i64)>, RepositoryError> {
        self.read(move |connection| {
            let (activity, created, id) = after.unwrap_or((i64::MAX, String::new(), String::new()));
            connection
                .prepare_cached(
                    "SELECT id, title, created_at, pinned, approval, project_id, last_activity
                     FROM conversation
                     WHERE (last_activity, created_at, id) < (?1, ?2, ?3)
                     ORDER BY last_activity DESC, created_at DESC, id DESC LIMIT ?4",
                )
                .map_err(storage)?
                .query_map(params![activity, created, id, limit], |row| {
                    Ok((read_conversation(row)?, row.get(6)?))
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Lee hasta `limit` mensajes de `chat`, desde el límite exclusivo indicado.
    /// Con `after` devuelve los más próximos ascendentes; sin él, los últimos (descendentes)
    /// antes de `before` o del final. `NotFound` si no existe el chat.
    pub async fn message_page(
        &self,
        chat: &str,
        before: Option<u32>,
        after: Option<u32>,
        limit: usize,
    ) -> Result<Vec<Message>, RepositoryError> {
        let chat = chat.to_owned();
        self.read(move |connection| {
            require_conversation(connection, &chat)?;
            let (query, bound) = if let Some(after) = after {
                (
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code FROM message
                  WHERE conversation_id = ?1 AND ordinal > ?2 ORDER BY ordinal ASC LIMIT ?3",
                    i64::from(after),
                )
            } else {
                (
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code FROM message
                  WHERE conversation_id = ?1 AND ordinal < ?2 ORDER BY ordinal DESC LIMIT ?3",
                    before.map_or(i64::from(u32::MAX) + 1, i64::from),
                )
            };
            connection
                .prepare_cached(query)
                .map_err(storage)?
                .query_map(params![chat, bound, limit], read_message)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Busca todos los términos literales, como comienzo de palabra, en el título o en un mismo
    /// mensaje visible.
    /// `offset` omite coincidencias y `limit` devuelve hasta 101, en orden estable.
    /// Una consulta vacía no coincide; más de 500 caracteres da `InvalidInput`.
    pub async fn search_conversations(
        &self,
        query: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<ConversationMatch>, RepositoryError> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if query.chars().count() > 500 || query.contains('\0') {
            return Err(RepositoryError::InvalidInput);
        }
        // Parámetros SQL evitan inyección SQL; el entrecomillado evita además la sintaxis MATCH.
        let query = query
            .split_whitespace()
            .map(|term| format!("\"{}\"*", term.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        self.read(move |connection| {
            connection
                .prepare_cached(
                    "SELECT c.id, c.title, NULL AS message_id, NULL AS ordinal, c.pinned, c.created_at
                       FROM conversation_fts JOIN conversation_search_key k ON k.rowid = conversation_fts.rowid
                       JOIN conversation c ON c.id = k.conversation_id
                       WHERE conversation_fts MATCH ?1
                     UNION ALL
                     SELECT c.id, c.title, m.id, m.ordinal, c.pinned, c.created_at
                       FROM message_fts JOIN message_search_key k ON k.rowid = message_fts.rowid
                       JOIN message m ON m.id = k.message_id
                       JOIN conversation c ON c.id = m.conversation_id
                       WHERE message_fts MATCH ?1
                     ORDER BY pinned DESC, created_at DESC, 1 DESC, ordinal DESC
                     LIMIT ?2 OFFSET ?3",
                )
                .map_err(storage)?
                .query_map(params![query, limit.min(101), offset], |row| {
                    Ok(ConversationMatch {
                        conversation_id: row.get(0)?,
                        title: row.get(1)?,
                        message_id: row.get(2)?,
                        ordinal: row.get(3)?,
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }
}

#[async_trait]
impl ConversationRepository for SqliteRepository {
    async fn create_conversation(&self, title: &str) -> Result<Conversation, RepositoryError> {
        let (id, title) = (uuid::Uuid::new_v4().to_string(), validate_title(title)?);
        self.write(move |connection| {
            connection
                .prepare_cached(
                    "INSERT INTO conversation (id, title, created_at, approval)
                     VALUES (?, ?, ?, (SELECT level FROM approval_default))",
                )
                .map_err(storage)?
                .execute(params![id, title, utc_now()])
                .map_err(storage)?;
            conversation(connection, &id)
        })
        .await
    }

    async fn list_conversations(&self) -> Result<Vec<Conversation>, RepositoryError> {
        self.read(|connection| {
            connection
                .prepare_cached(&format!(
                    "{CONVERSATION_SQL} ORDER BY pinned DESC, created_at DESC, id DESC"
                ))
                .map_err(storage)?
                .query_map([], read_conversation)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Valida y guarda el título; la misma transacción mantiene el índice de búsqueda.
    async fn rename_conversation(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<Conversation, RepositoryError> {
        let id = conversation_id.to_owned();
        let title = validate_title(title)?;
        self.write(move |connection| {
            connection
                .prepare_cached("UPDATE conversation SET title = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![title, id])
                .map_err(storage)?;
            conversation(connection, &id)
        })
        .await
    }

    async fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> Result<Conversation, RepositoryError> {
        let id = conversation_id.to_owned();
        self.write(move |connection| {
            connection
                .prepare_cached("UPDATE conversation SET pinned = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![pinned, id])
                .map_err(storage)?;
            conversation(connection, &id)
        })
        .await
    }

    async fn set_conversation_approval(
        &self,
        conversation_id: &str,
        level: crate::ApprovalLevel,
    ) -> Result<Conversation, RepositoryError> {
        let id = conversation_id.to_owned();
        self.write(move |connection| {
            connection
                .prepare_cached("UPDATE conversation SET approval = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![level.as_str(), id])
                .map_err(storage)?;
            conversation(connection, &id)
        })
        .await
    }

    /// Asigna el proyecto o lo quita; un chat o proyecto ausente da `NotFound`.
    async fn set_conversation_project(
        &self,
        conversation_id: &str,
        project_id: Option<String>,
    ) -> Result<Conversation, RepositoryError> {
        let id = conversation_id.to_owned();
        self.write(move |connection| {
            require_project(connection, project_id.as_deref())?;
            connection
                .prepare_cached("UPDATE conversation SET project_id = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![project_id, id])
                .map_err(storage)?;
            conversation(connection, &id)
        })
        .await
    }

    async fn messages(&self, conversation_id: &str) -> Result<Vec<Message>, RepositoryError> {
        let id = conversation_id.to_owned();
        self.read(move |connection| {
            require_conversation(connection, &id)?;
            connection
                .prepare_cached(
                    "SELECT id, conversation_id, ordinal, role, content, created_at, status, reply_to, error_code FROM message
                     WHERE conversation_id = ? ORDER BY ordinal",
                )
                .map_err(storage)?
                .query_map([&id], read_message)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    async fn recent_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<Message>, RepositoryError> {
        let mut messages = self
            .message_page(conversation_id, None, None, limit.min(u32::MAX as usize))
            .await?;
        messages.reverse();
        Ok(messages)
    }

    /// Agrega el mensaje con un id nuevo; propaga `NotFound` si no existe el chat.
    async fn append_message(
        &self,
        conversation_id: &str,
        role: MessageRole,
        content: &str,
    ) -> Result<Message, RepositoryError> {
        let id = conversation_id.to_owned();
        let content = content.to_owned();
        self.write(move |connection| {
            require_conversation(connection, &id)?;
            insert_message(
                connection,
                &uuid::Uuid::new_v4().to_string(),
                &id,
                role,
                &content,
                None,
            )
        })
        .await
    }

    async fn attach_task(
        &self,
        conversation_id: &str,
        task_id: &str,
    ) -> Result<(), RepositoryError> {
        let conversation_id = conversation_id.to_owned();
        let task_id = task_id.to_owned();
        self.write(move |connection| {
            require_conversation(connection, &conversation_id)?;
            let changed = connection
                .prepare_cached("UPDATE task SET conversation_id = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![conversation_id, task_id])
                .map_err(storage)?;
            if changed == 0 {
                return Err(RepositoryError::NotFound);
            }
            Ok(())
        })
        .await
    }

    async fn conversation_task_ids(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<String>, RepositoryError> {
        let id = conversation_id.to_owned();
        self.read(move |connection| {
            require_conversation(connection, &id)?;
            connection
                .prepare_cached(
                    "SELECT id FROM task WHERE conversation_id = ? ORDER BY created_at, id",
                )
                .map_err(storage)?
                .query_map([&id], |row| row.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    async fn delete_conversation(
        &self,
        conversation_id: &str,
        tasks: DeleteTasks,
    ) -> Result<ConversationDeletion, RepositoryError> {
        let id = conversation_id.to_owned();
        self.write(move |connection| {
            require_conversation(connection, &id)?;
            let mut tasks_removed = Vec::new();
            if tasks == DeleteTasks::Include {
                let linked: Vec<String> = connection
                    .prepare_cached(
                        "SELECT id FROM task WHERE conversation_id = ? ORDER BY created_at, id",
                    )
                    .map_err(storage)?
                    .query_map([&id], |row| row.get(0))
                    .map_err(storage)?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(storage)?;
                // Check every task first so an active one aborts before anything is removed.
                for task_id in &linked {
                    ensure_deletable(connection, task_id)?;
                }
                for task_id in &linked {
                    tasks_removed.push(delete_task_in(connection, task_id)?);
                }
            }
            let messages_removed: u32 = connection
                .prepare_cached("SELECT COUNT(*) FROM message WHERE conversation_id = ?")
                .map_err(storage)?
                .query_row([&id], |row| row.get(0))
                .map_err(storage)?;
            // Messages cascade; tasks that were kept are unlinked by ON DELETE SET NULL.
            connection
                .prepare_cached("DELETE FROM conversation WHERE id = ?")
                .map_err(storage)?
                .execute([&id])
                .map_err(storage)?;
            Ok(ConversationDeletion {
                messages_removed,
                tasks_removed,
            })
        })
        .await
    }
}

fn read_feedback(row: &Row<'_>) -> rusqlite::Result<Feedback> {
    Ok(Feedback {
        id: row.get(0)?,
        task_id: row.get(1)?,
        attempt_id: row.get(2)?,
        rating: from_enum_text(row.get(3)?, 3)?,
        reason: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn validate_feedback(
    connection: &Connection,
    feedback: &NewFeedback,
) -> Result<Option<String>, RepositoryError> {
    let exists = connection
        .prepare_cached("SELECT 1 FROM task WHERE id = ?")
        .map_err(storage)?
        .exists([&feedback.task_id])
        .map_err(storage)?;
    if !exists {
        return Err(RepositoryError::NotFound);
    }
    let belongs = connection
        .prepare_cached("SELECT 1 FROM attempt WHERE id = ? AND task_id = ?")
        .map_err(storage)?
        .exists(params![feedback.attempt_id, feedback.task_id])
        .map_err(storage)?;
    if !belongs {
        return Err(RepositoryError::NotFound);
    }
    feedback.clean_reason()
}

#[async_trait]
impl FeedbackRepository for SqliteRepository {
    async fn save_feedback(&self, feedback: &NewFeedback) -> Result<Feedback, RepositoryError> {
        let feedback = feedback.clone();
        self.write(move |connection| {
            let reason = validate_feedback(connection, &feedback)?;
            // One rating per attempt: the second save replaces rating and reason.
            let now = utc_now();
            connection
                .prepare_cached(
                    "INSERT INTO feedback (id, task_id, attempt_id, rating, reason, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?)
                     ON CONFLICT(attempt_id) DO UPDATE
                     SET rating = excluded.rating, reason = excluded.reason, updated_at = excluded.updated_at
                     RETURNING id, task_id, attempt_id, rating, reason, created_at, updated_at",
                )
                .map_err(storage)?
                .query_row(
                    params![
                        uuid::Uuid::new_v4().to_string(),
                        feedback.task_id,
                        feedback.attempt_id,
                        enum_text(feedback.rating)?,
                        reason,
                        now.clone(),
                        now,
                    ],
                    read_feedback,
                )
                .map_err(storage)
        })
        .await
    }

    async fn feedback_for_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<Feedback>, RepositoryError> {
        let attempt_id = attempt_id.to_owned();
        self.read(move |connection| {
            connection
                .prepare_cached(
                    "SELECT id, task_id, attempt_id, rating, reason, created_at, updated_at
                     FROM feedback WHERE attempt_id = ?",
                )
                .map_err(storage)?
                .query_row([&attempt_id], read_feedback)
                .optional()
                .map_err(storage)
        })
        .await
    }

    async fn feedback_for_task(&self, task_id: &str) -> Result<Vec<Feedback>, RepositoryError> {
        let task_id = task_id.to_owned();
        self.read(move |connection| {
            connection
                .prepare_cached(
                    "SELECT id, task_id, attempt_id, rating, reason, created_at, updated_at
                     FROM feedback WHERE task_id = ? ORDER BY created_at, id",
                )
                .map_err(storage)?
                .query_map([&task_id], read_feedback)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }
}

#[async_trait]
impl ActivityReader for SqliteRepository {
    async fn get_task(&self, task_id: &str) -> Result<Option<Task>, RepositoryError> {
        let task_id = task_id.to_owned();
        self.read(move |connection| {
            let mut task = connection
                .prepare_cached("SELECT id, objective, created_at FROM task WHERE id = ?")
                .map_err(storage)?
                .query_row([task_id], task_header)
                .optional()
                .map_err(storage)?;
            if let Some(task) = &mut task {
                read_attempts(connection, task)?;
            }
            Ok(task)
        })
        .await
    }

    async fn snapshot(&self) -> Result<ActivitySnapshot, RepositoryError> {
        self.activity_page(None).await
    }

    async fn task_history_before(
        &self,
        before: crate::TaskHistoryCursor,
    ) -> Result<ActivitySnapshot, RepositoryError> {
        self.activity_page(Some(before)).await
    }
}

impl SqliteRepository {
    /// Within one read transaction, reads a bounded page and all its attempts in bulk.
    /// Only the initial page includes older live tasks.
    async fn activity_page(
        &self,
        before: Option<crate::TaskHistoryCursor>,
    ) -> Result<ActivitySnapshot, RepositoryError> {
        self.read(move |connection| {
            let cursor = connection
                .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'task_event'")
                .map_err(storage)?
                .query_row([], |row| row.get(0))
                .optional()
                .map_err(storage)?
                .unwrap_or(0);
            let (selection, values) = match before.as_ref() {
                Some(bound) => (
                    "WHERE (created_at, id) < (?2, ?3)",
                    vec![&bound.created_at, &bound.id],
                ),
                None => ("", Vec::new()),
            };
            let query = format!(
                "SELECT id, objective, created_at FROM task {selection}
                 ORDER BY created_at DESC, id DESC LIMIT ?1"
            );
            let limit = crate::TASK_HISTORY_PAGE_SIZE + 1;
            let bindings = std::iter::once(&limit as &dyn rusqlite::ToSql).chain(
                values
                    .into_iter()
                    .map(|value| value as &dyn rusqlite::ToSql),
            );
            let mut tasks: Vec<Task> = connection
                .prepare_cached(&query)
                .map_err(storage)?
                .query_map(rusqlite::params_from_iter(bindings), task_header)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            let history_before = if tasks.len() == limit {
                tasks.pop();
                tasks.last().map(crate::TaskHistoryCursor::from)
            } else {
                None
            };
            if before.is_none() {
                // Drive the join from the partial live-attempt index. An ordinary
                // JOIN can scan every task in date order to avoid sorting.
                let mut statement = connection
                    .prepare_cached(
                        "SELECT t.id, t.objective, t.created_at FROM attempt a
                     CROSS JOIN task t ON t.id = a.task_id
                     WHERE a.state IN ('queued','running','cancelling')
                     ORDER BY t.created_at DESC, t.id DESC",
                    )
                    .map_err(storage)?;
                for active in statement.query_map([], task_header).map_err(storage)? {
                    let active = active.map_err(storage)?;
                    if !tasks.iter().any(|task| task.id == active.id) {
                        tasks.push(active);
                    }
                }
            }
            let ids = serde_json::to_string(&tasks.iter().map(|task| &task.id).collect::<Vec<_>>())
                .map_err(storage)?;
            let mut by_task = std::collections::HashMap::<String, Vec<Attempt>>::new();
            let query = format!(
                "{ATTEMPTS_SQL} WHERE a.task_id IN (SELECT value FROM json_each(?))
                 ORDER BY a.task_id, a.attempt_no"
            );
            let mut statement = connection.prepare_cached(&query).map_err(storage)?;
            for row in statement
                .query_map([ids], |row| Ok((row.get(21)?, read_attempt(row)?)))
                .map_err(storage)?
            {
                let (id, attempt) = row.map_err(storage)?;
                by_task.entry(id).or_default().push(attempt);
            }
            for task in &mut tasks {
                task.attempts = by_task.remove(&task.id).unwrap_or_default();
            }
            Ok(ActivitySnapshot {
                schema_version: SCHEMA_VERSION,
                cursor,
                tasks,
                history_before,
            })
        })
        .await
    }
}

const PROFILE_SQL: &str = "
    SELECT id, name, kind, provider_id, model, reasoning, prompt, expires_at
    FROM profile";
const CATALOG_ITEM_SQL: &str = "SELECT id, name, kind, version, read_only FROM catalog_item";

fn read_profile(row: &Row<'_>) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: from_enum_text(row.get(2)?, 2)?,
        provider_id: row.get(3)?,
        model: row.get(4)?,
        reasoning: from_enum_text(row.get(5)?, 5)?,
        prompt: row.get(6)?,
        expires_at: row
            .get::<_, Option<i64>>(7)?
            .map(|deadline| {
                u64::try_from(deadline).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(7, Type::Integer, Box::new(error))
                })
            })
            .transpose()?,
    })
}

fn load_profiles(connection: &Connection) -> Result<Vec<Profile>, RepositoryError> {
    connection
        .prepare_cached(&format!("{PROFILE_SQL} ORDER BY created_at, id"))
        .map_err(storage)?
        .query_map([], read_profile)
        .map_err(storage)?
        .collect::<rusqlite::Result<_>>()
        .map_err(storage)
}

/// Deletes the temporaries whose deadline has passed, so they stop being listed,
/// selectable and re-creatable under their id (same pruning as `ProfileStore::list`).
fn prune_expired_profiles(connection: &Connection, now: u64) -> Result<(), RepositoryError> {
    connection
        .prepare_cached("DELETE FROM profile WHERE kind = 'temporary' AND expires_at <= ?")
        .map_err(storage)?
        .execute([now])
        .map_err(storage)?;
    Ok(())
}

fn insert_profile(connection: &Connection, profile: &Profile) -> Result<(), RepositoryError> {
    // Admission already bounded the deadline; a failure here is a bug, not a NULL.
    let expires_at = profile
        .expires_at
        .map(i64::try_from)
        .transpose()
        .map_err(storage)?;
    connection
        .prepare_cached(
            "INSERT INTO profile
                (id, name, kind, provider_id, model, reasoning, prompt, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .map_err(storage)?
        .execute(params![
            profile.id,
            profile.name,
            enum_text(profile.kind)?,
            profile.provider_id,
            profile.model,
            enum_text(profile.reasoning)?,
            profile.prompt,
            expires_at,
            utc_now(),
        ])
        .map_err(storage)?;
    Ok(())
}

/// Fails with `NotFound` unless the stored profile exists; returns its kind
/// and deadline, to tell a live temporary from an expired one.
fn require_stored_profile(
    connection: &Connection,
    id: &str,
) -> Result<(ProfileKind, Option<u64>), RepositoryError> {
    let (kind, expires_at): (String, Option<i64>) = connection
        .prepare_cached("SELECT kind, expires_at FROM profile WHERE id = ?")
        .map_err(storage)?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
        .map_err(storage)?
        .ok_or(ProfileError::UnknownId(id.to_owned()))?;
    let kind = from_enum_text(kind, 0).map_err(storage)?;
    let expires_at = expires_at.map(u64::try_from).transpose().map_err(storage)?;
    Ok((kind, expires_at))
}

#[async_trait]
impl ProfileRepository for SqliteRepository {
    async fn list_profiles(&self, now: u64) -> Result<Vec<Profile>, RepositoryError> {
        // One write() call: pruning and reading commit together, through the single writer.
        self.write(move |connection| {
            prune_expired_profiles(connection, now)?;
            load_profiles(connection)
        })
        .await
    }

    async fn add_profile(
        &self,
        profile: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError> {
        let profile = profile.clone();
        let catalog = catalog.to_vec();
        self.write(move |connection| {
            if profile.kind == ProfileKind::Predefined || profile.id.starts_with("predefined-") {
                return Err(ProfileError::PredefinedImmutable(profile.id).into());
            }
            let exists = connection
                .prepare_cached("SELECT 1 FROM profile WHERE id = ?")
                .map_err(storage)?
                .exists([&profile.id])
                .map_err(storage)?;
            if exists {
                return Err(ProfileError::DuplicateId(profile.id).into());
            }
            validate(&profile, &catalog, now)?;
            insert_profile(connection, &profile)
        })
        .await
    }

    async fn update_profile(
        &self,
        id: &str,
        replacement: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError> {
        let id = id.to_owned();
        let replacement = replacement.clone();
        let catalog = catalog.to_vec();
        self.write(move |connection| {
            let (stored_kind, stored_expires_at) = require_stored_profile(connection, &id)?;
            if replacement.id != id {
                return Err(ProfileError::IdentityChange {
                    id,
                    replacement_id: replacement.id,
                }
                .into());
            }
            if replacement.kind != stored_kind {
                return Err(ProfileError::KindChange {
                    id,
                    from: stored_kind,
                    to: replacement.kind,
                }
                .into());
            }
            // An expired temporary must not be revived: the replacement may look
            // valid, but the stored deadline has already passed.
            if stored_kind == ProfileKind::Temporary
                && stored_expires_at.is_some_and(|deadline| now >= deadline)
            {
                return Err(ProfileError::Expired(id).into());
            }
            validate(&replacement, &catalog, now)?;
            let expires_at = replacement
                .expires_at
                .map(i64::try_from)
                .transpose()
                .map_err(storage)?;
            let changed = connection
                .prepare_cached(
                    "UPDATE profile
                     SET name = ?, provider_id = ?, model = ?, reasoning = ?, prompt = ?, expires_at = ?
                     WHERE id = ? AND kind = ?",
                )
                .map_err(storage)?
                .execute(params![
                    replacement.name,
                    replacement.provider_id,
                    replacement.model,
                    enum_text(replacement.reasoning)?,
                    replacement.prompt,
                    expires_at,
                    replacement.id,
                    enum_text(stored_kind)?,
                ])
                .map_err(storage)?;
            if changed == 0 {
                return Err(ProfileError::UnknownId(replacement.id).into());
            }
            Ok(())
        })
        .await
    }

    async fn remove_profile(&self, id: &str) -> Result<(), RepositoryError> {
        let id = id.to_owned();
        self.write(move |connection| {
            let changed = connection
                .prepare_cached("DELETE FROM profile WHERE id = ?")
                .map_err(storage)?
                .execute([&id])
                .map_err(storage)?;
            if changed == 0 {
                return Err(ProfileError::UnknownId(id).into());
            }
            Ok(())
        })
        .await
    }

    async fn select_profile(
        &self,
        id: &str,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<Profile, RepositoryError> {
        let id = id.to_owned();
        let catalog = catalog.to_vec();
        self.read(move |connection| {
            let profile = connection
                .prepare_cached(&format!("{PROFILE_SQL} WHERE id = ?"))
                .map_err(storage)?
                .query_row([&id], read_profile)
                .optional()
                .map_err(storage)?
                .ok_or(ProfileError::UnknownId(id))?;
            validate(&profile, &catalog, now)?;
            Ok(profile)
        })
        .await
    }
}

fn read_catalog_item(row: &Row<'_>) -> rusqlite::Result<CatalogItem> {
    Ok(CatalogItem {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: from_enum_text(row.get(2)?, 2)?,
        version: row.get(3)?,
        read_only: row.get(4)?,
    })
}

/// Loads the stored profile (if any) and checks that the id names a profile the
/// catalog can be assigned to at `now`: one of the two known predefined ids or
/// a stored, unexpired profile. Callers run it inside their transaction so
/// existence, validity and the assignment are decided atomically.
fn ensure_profile_holder(
    connection: &Connection,
    profile_id: &str,
    now: u64,
) -> Result<(), RepositoryError> {
    let stored = connection
        .prepare_cached(&format!("{PROFILE_SQL} WHERE id = ?"))
        .map_err(storage)?
        .query_row([profile_id], read_profile)
        .optional()
        .map_err(storage)?;
    ensure_assignable_profile(stored.as_ref(), profile_id, now)
}

#[async_trait]
impl CatalogRepository for SqliteRepository {
    async fn register_item(&self, item: &CatalogItem) -> Result<(), RepositoryError> {
        let item = item.clone();
        // Same shape rules as the in-memory store, before touching the base.
        validate_item(&item)?;
        self.write(move |connection| {
            let exists = connection
                .prepare_cached("SELECT 1 FROM catalog_item WHERE id = ?")
                .map_err(storage)?
                .exists([&item.id])
                .map_err(storage)?;
            if exists {
                return Err(CatalogError::DuplicateItem(item.id).into());
            }
            connection
                .prepare_cached(
                    "INSERT INTO catalog_item (id, name, kind, version, read_only)
                     VALUES (?, ?, ?, ?, ?)",
                )
                .map_err(storage)?
                .execute(params![
                    item.id,
                    item.name,
                    enum_text(item.kind)?,
                    item.version,
                    item.read_only,
                ])
                .map_err(storage)?;
            Ok(())
        })
        .await
    }

    async fn catalog_items(&self) -> Result<Vec<CatalogItem>, RepositoryError> {
        self.read(|connection| {
            connection
                .prepare_cached(&format!("{CATALOG_ITEM_SQL} ORDER BY id"))
                .map_err(storage)?
                .query_map([], read_catalog_item)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    async fn assign_item(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<(), RepositoryError> {
        let profile_id = profile_id.to_owned();
        let item_id = item_id.to_owned();
        self.write(move |connection| {
            let exists = connection
                .prepare_cached("SELECT 1 FROM catalog_item WHERE id = ?")
                .map_err(storage)?
                .exists([&item_id])
                .map_err(storage)?;
            if !exists {
                return Err(CatalogError::UnknownItem(item_id).into());
            }
            // One write() call: item existence, holder existence and validity,
            // and the assignment itself commit together.
            ensure_profile_holder(connection, &profile_id, now)?;
            // Assigning twice is idempotent.
            connection
                .prepare_cached(
                    "INSERT OR IGNORE INTO catalog_assignment (profile_id, item_id)
                     VALUES (?, ?)",
                )
                .map_err(storage)?
                .execute(params![profile_id, item_id])
                .map_err(storage)?;
            Ok(())
        })
        .await
    }

    async fn revoke_item(&self, profile_id: &str, item_id: &str) -> Result<bool, RepositoryError> {
        let profile_id = profile_id.to_owned();
        let item_id = item_id.to_owned();
        self.write(move |connection| {
            let changed = connection
                .prepare_cached(
                    "DELETE FROM catalog_assignment WHERE profile_id = ? AND item_id = ?",
                )
                .map_err(storage)?
                .execute(params![profile_id, item_id])
                .map_err(storage)?;
            Ok(changed > 0)
        })
        .await
    }

    async fn revoke_item_everywhere(&self, item_id: &str) -> Result<usize, RepositoryError> {
        let item_id = item_id.to_owned();
        self.write(move |connection| {
            connection
                .prepare_cached("DELETE FROM catalog_assignment WHERE item_id = ?")
                .map_err(storage)?
                .execute([&item_id])
                .map_err(storage)
        })
        .await
    }

    async fn is_item_allowed(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<bool, RepositoryError> {
        let profile_id = profile_id.to_owned();
        let item_id = item_id.to_owned();
        self.read(move |connection| {
            // Holder validated in the same read: expired or unknown profiles
            // expose no permission even before the next pruning.
            ensure_profile_holder(connection, &profile_id, now)?;
            connection
                .prepare_cached(
                    "SELECT 1 FROM catalog_assignment WHERE profile_id = ? AND item_id = ?",
                )
                .map_err(storage)?
                .exists(params![profile_id, item_id])
                .map_err(storage)
        })
        .await
    }

    async fn effective_items(
        &self,
        profile_id: &str,
        now: u64,
    ) -> Result<Vec<CatalogItem>, RepositoryError> {
        let profile_id = profile_id.to_owned();
        self.read(move |connection| {
            ensure_profile_holder(connection, &profile_id, now)?;
            connection
                .prepare_cached(&format!(
                    "{CATALOG_ITEM_SQL} i
                     JOIN catalog_assignment a ON a.item_id = i.id
                     WHERE a.profile_id = ?
                     ORDER BY i.id"
                ))
                .map_err(storage)?
                .query_map([&profile_id], read_catalog_item)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }
}

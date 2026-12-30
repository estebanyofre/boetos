//! Consumo, topes por ejecución y purga del historial vencido.
//!
//! La vista previa y el borrado comparten las mismas condiciones: lo que se anuncia es lo que
//! se borra. Nada de esto alcanza a memorias, mensajes, chats fijados ni trabajo en curso.
use super::*;
use crate::{HistoryCount, ModelUsage, RunLimits, limits::utc_from_secs};

/// Tareas terminadas antes de `?1` (RFC 3339) que no son de un chat fijado.
pub(super) const STALE_TASKS: &str = "FROM task t
    WHERE NOT EXISTS (SELECT 1 FROM attempt a
        WHERE a.task_id=t.id AND a.state IN ('queued','running','cancelling'))
    AND NOT EXISTS (SELECT 1 FROM conversation c WHERE c.id=t.conversation_id AND c.pinned=1)
    AND COALESCE((SELECT MAX(b.ended_at) FROM attempt b WHERE b.task_id=t.id),t.created_at)<?1";

/// Ejecuciones terminadas antes de `?1` (segundos), sin ayudantes vivos ni chat fijado.
const STALE_RUNS: &str = "FROM agent_run t
    WHERE t.state NOT IN ('queued','running') AND COALESCE(t.finished_at,t.created_at)<?1
    AND NOT EXISTS (SELECT 1 FROM agent_run h
        WHERE h.parent_run_id=t.id AND h.state IN ('queued','running'))
    AND NOT EXISTS (SELECT 1 FROM conversation c WHERE c.id=t.conversation_id AND c.pinned=1)";

const STALE_CALLS: &str = "FROM tool_call t
    WHERE t.state NOT IN ('pending','running') AND COALESCE(t.finished_at,t.started_at)<?1";

/// Una ejecución que otra viva está retomando sigue en uso.
const STALE_WORKFLOW_RUNS: &str = "FROM workflow_run t
    WHERE t.state NOT IN ('queued','running','waiting_for_human')
    AND COALESCE(t.ended_at,t.started_at)<?1
    AND NOT EXISTS (SELECT 1 FROM workflow_run w
        WHERE w.resumed_from=t.id AND w.state IN ('queued','running','waiting_for_human'))";

/// Avisados o perdidos antes de `?1` (segundos); un pendiente nunca vence.
const STALE_REMINDERS: &str = "FROM reminder t WHERE COALESCE(t.fired_at,t.lost_at)<?1";

fn delete(
    db: &Connection,
    table: &str,
    stale: &str,
    cutoff: u64,
    limit: u32,
) -> Result<u64, RepositoryError> {
    let sql = format!("DELETE FROM {table} WHERE id IN (SELECT t.id {stale} LIMIT ?2)");
    db.prepare_cached(&sql)
        .map_err(storage)?
        .execute(params![cutoff, limit])
        .map(|n| n as u64)
        .map_err(storage)
}

impl SqliteRepository {
    /// Topes vigentes para cada ejecución y cada respuesta del chat.
    pub async fn run_limits(&self) -> Result<RunLimits, RepositoryError> {
        self.read(|db| {
            db.query_row("SELECT max_secs,max_tokens FROM run_limit", [], |r| {
                Ok(RunLimits {
                    max_secs: r.get(0)?,
                    max_tokens: r.get(1)?,
                })
            })
            .map_err(storage)
        })
        .await
    }

    /// Cambia los topes; rigen desde la próxima ejecución o respuesta. `InvalidInput` si
    /// alguno es cero.
    pub async fn set_run_limits(&self, limits: RunLimits) -> Result<(), RepositoryError> {
        limits.validate()?;
        self.write(move |db| {
            db.execute(
                "UPDATE run_limit SET max_secs=?,max_tokens=?",
                params![limits.max_secs, limits.max_tokens],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Suma al total de una ejecución lo que gastó una llamada al modelo. Un id que no existe
    /// no hace nada.
    pub async fn add_run_usage(
        &self,
        run_id: String,
        spent: ModelUsage,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET provider=?,model=?,input_tokens=input_tokens+?,
                    output_tokens=output_tokens+?,tokens_estimated=max(tokens_estimated,?)
                 WHERE id=?",
                params![
                    spent.provider,
                    spent.model,
                    spent.input_tokens,
                    spent.output_tokens,
                    spent.estimated,
                    run_id
                ],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Guarda lo que costó una respuesta ya escrita en un chat. Se borra con su mensaje.
    pub async fn save_message_usage(
        &self,
        message_id: String,
        spent: ModelUsage,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "INSERT OR REPLACE INTO message_usage VALUES(?,?,?,?,?,?)",
                params![
                    message_id,
                    spent.provider,
                    spent.model,
                    spent.input_tokens,
                    spent.output_tokens,
                    spent.estimated
                ],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Lo que costó una respuesta; `None` si es anterior al registro o no es del agente.
    pub async fn message_usage(
        &self,
        message_id: String,
    ) -> Result<Option<ModelUsage>, RepositoryError> {
        self.read(move |db| {
            db.query_row(
                "SELECT provider,model,input_tokens,output_tokens,tokens_estimated
                 FROM message_usage WHERE message_id=?",
                [message_id],
                |r| {
                    Ok(ModelUsage {
                        provider: r.get(0)?,
                        model: r.get(1)?,
                        input_tokens: r.get(2)?,
                        output_tokens: r.get(3)?,
                        estimated: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(storage)
        })
        .await
    }

    /// Cuánto historial terminado hay antes de `cutoff` (segundos Unix): lo que se borraría.
    pub async fn history_before(&self, cutoff: u64) -> Result<HistoryCount, RepositoryError> {
        self.read(move |db| {
            let count = |stale: &str, at: &dyn rusqlite::ToSql| {
                db.query_row(&format!("SELECT COUNT(*) {stale}"), [at], |r| r.get(0))
                    .map_err(storage)
            };
            Ok(HistoryCount {
                tasks: count(STALE_TASKS, &utc_from_secs(cutoff))?,
                runs: count(STALE_RUNS, &cutoff)?,
                tool_calls: count(STALE_CALLS, &cutoff)?,
                workflow_runs: count(STALE_WORKFLOW_RUNS, &cutoff)?,
                reminders: count(STALE_REMINDERS, &cutoff)?,
            })
        })
        .await
    }

    /// Borra hasta `limit` ejecuciones, llamadas MCP, ejecuciones de workflows y recordatorios vencidos de cada
    /// tipo, con sus pasos, y devuelve cuántas. Repetir hasta que venga vacío: en lotes, el resto
    /// de la app puede escribir entre medio. Las tareas se purgan con
    /// [`TaskService::purge_history_before`](crate::TaskService::purge_history_before), que avisa.
    pub async fn purge_runs_before(
        &self,
        cutoff: u64,
        limit: u32,
    ) -> Result<HistoryCount, RepositoryError> {
        self.write(move |db| {
            Ok(HistoryCount {
                tasks: 0,
                runs: delete(db, "agent_run", STALE_RUNS, cutoff, limit)?,
                tool_calls: delete(db, "tool_call", STALE_CALLS, cutoff, limit)?,
                workflow_runs: delete(db, "workflow_run", STALE_WORKFLOW_RUNS, cutoff, limit)?,
                reminders: delete(db, "reminder", STALE_REMINDERS, cutoff, limit)?,
            })
        })
        .await
    }
}

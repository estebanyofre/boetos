//! Adaptador SQLite del planificador de workflows
//! (`boetos_workflows::engine::scheduler::SchedulerStore`): cursores por
//! disparador y configuración (topes e interruptor).
//!
//! Guarda lo que el planificador ya decidió; no interpreta cursores.

use boetos_workflows::{
    StoreError,
    engine::scheduler::{PollState, SchedulerConfig, SchedulerStore, TriggerState},
    engine::{RunRecord, RunStore},
};

use super::*;

/// Rango admitido para los dos topes, tal como los normaliza el planificador.
const LIMITS: (i64, i64) = (1, 1000);

fn store_error(error: RepositoryError) -> StoreError {
    StoreError::Storage(error.to_string())
}

fn corrupt(what: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        Type::Text,
        format!("{what} inválido en la base: {value}").into(),
    )
}

const STATE_COLUMNS: &str = "version,next_fire_at,last_measurement_at,measurements,last_error,poll,\
    pending_at,pending_until,pending_reason,last_skip_at,last_skip_reason";
const PENDING: &str = "workflow_id=?1 AND trigger_id=?2 AND version=?3 AND pending_at=?4
    AND EXISTS(SELECT 1 FROM workflow WHERE id=?1 AND current_version=?3 AND status='active')
    AND NOT EXISTS(SELECT 1 FROM workflow_scheduler WHERE id=1 AND paused=1)";

/// Lee un cursor de una fila; las columnas del cursor empiezan en `offset`.
fn state_of(row: &Row<'_>, offset: usize) -> rusqlite::Result<TriggerState> {
    let poll: String = row.get(5 + offset)?;
    Ok(TriggerState {
        version: row.get(offset)?,
        next_fire_at: row.get(1 + offset)?,
        last_measurement_at: row.get(2 + offset)?,
        measurements: row.get(3 + offset)?,
        last_error: row.get(4 + offset)?,
        poll: serde_json::from_str(&poll)
            .map_err(|error| corrupt("estado de sondeo", &error.to_string()))?,
        pending_at: row.get(6 + offset)?,
        pending_until: row.get(7 + offset)?,
        pending_reason: row.get(8 + offset)?,
        last_skip_at: row.get(9 + offset)?,
        last_skip_reason: row.get(10 + offset)?,
    })
}

#[async_trait::async_trait]
impl SchedulerStore for SqliteRepository {
    async fn load_trigger(
        &self,
        workflow: &str,
        trigger: &str,
    ) -> Result<Option<TriggerState>, StoreError> {
        let workflow = workflow.to_owned();
        let trigger = trigger.to_owned();
        self.read(move |db| {
            db.query_row(
                &format!(
                    "SELECT {STATE_COLUMNS} FROM workflow_trigger_state WHERE workflow_id=? AND trigger_id=?"
                ),
                params![workflow, trigger],
                |row| state_of(row, 0),
            )
            .optional()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn save_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        state: &TriggerState,
    ) -> Result<(), StoreError> {
        let workflow = workflow.to_owned();
        let trigger = trigger.to_owned();
        let state = state.clone();
        self.write(move |db| {
            let poll = serde_json::to_string(&state.poll).map_err(storage)?;
            let changed = db.execute(
                "INSERT INTO workflow_trigger_state(workflow_id,trigger_id,version,next_fire_at,\
                  last_measurement_at,measurements,last_error,poll,pending_at,pending_until,pending_reason,last_skip_at,last_skip_reason)
                  SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13
                  WHERE ?9 IS NULL OR EXISTS(SELECT 1 FROM workflow WHERE id=?1 AND current_version=?3 AND status='active')
                  ON CONFLICT(workflow_id,trigger_id) DO UPDATE SET version=excluded.version,\
                  next_fire_at=excluded.next_fire_at,last_measurement_at=excluded.last_measurement_at,\
                  measurements=excluded.measurements,last_error=excluded.last_error,poll=excluded.poll,
                  pending_at=excluded.pending_at,pending_until=excluded.pending_until,pending_reason=excluded.pending_reason,
                  last_skip_at=excluded.last_skip_at,last_skip_reason=excluded.last_skip_reason
                  WHERE workflow_trigger_state.version<=excluded.version",
                params![
                    workflow,
                    trigger,
                    state.version,
                    state.next_fire_at,
                    state.last_measurement_at,
                    state.measurements,
                    state.last_error,
                    poll,
                    state.pending_at,
                    state.pending_until,
                    state.pending_reason,
                    state.last_skip_at,
                    state.last_skip_reason
                ],
            )
            .map_err(storage)?;
            if changed == 0 {
                return Err(RepositoryError::NotFound);
            }
            Ok(())
        })
        .await
        .map_err(store_error)
    }

    async fn admit_trigger(
        &self,
        _runs: &dyn RunStore,
        run: &RunRecord,
        trigger: &str,
        at: u64,
    ) -> Result<bool, StoreError> {
        let run = run.clone();
        let trigger = trigger.to_owned();
        self.write(move |db| {
            let changed = db.execute(
                &format!("UPDATE workflow_trigger_state SET pending_at=NULL,pending_until=NULL,pending_reason=NULL WHERE {PENDING}"),
                params![run.workflow_id, trigger, run.version, at],
            ).map_err(storage)?;
            if changed == 0 {
                return Ok(false);
            }
            super::workflow_runs::write_run(db, &run, true)?;
            Ok(true)
        }).await.map_err(store_error)
    }

    async fn block_trigger(
        &self,
        workflow: &str,
        trigger: &str,
        version: u32,
        at: u64,
        reason: &str,
        expired: bool,
    ) -> Result<bool, StoreError> {
        let (workflow, trigger, reason) =
            (workflow.to_owned(), trigger.to_owned(), reason.to_owned());
        self.write(move |db| {
            let assignments = if expired {
                "last_skip_at=pending_at,last_skip_reason=?5,pending_at=NULL,pending_until=NULL,pending_reason=NULL"
            } else {
                "pending_reason=?5"
            };
            db.execute(
                &format!("UPDATE workflow_trigger_state SET {assignments} WHERE {PENDING}"),
                params![workflow, trigger, version, at, reason],
            ).map(|changed| changed != 0).map_err(storage)
        }).await.map_err(store_error)
    }

    async fn reset_triggers(&self, workflow: &str) -> Result<(), StoreError> {
        let workflow = workflow.to_owned();
        self.write(move |db| {
            db.execute(
                "DELETE FROM workflow_trigger_state WHERE workflow_id=? AND last_skip_at IS NULL",
                [&workflow],
            ).map_err(storage)?;
            let poll = serde_json::to_string(&PollState::default()).map_err(storage)?;
            db.execute(
                "UPDATE workflow_trigger_state SET next_fire_at=NULL,last_measurement_at=NULL,measurements=0,
                 last_error=NULL,poll=?,pending_at=NULL,pending_until=NULL,pending_reason=NULL WHERE workflow_id=?",
                params![poll, workflow],
            ).map_err(storage)?;
            Ok(())
        })
        .await
        .map_err(store_error)
    }

    async fn triggers(&self) -> Result<Vec<(String, String, TriggerState)>, StoreError> {
        self.read(move |db| {
            db.prepare(&format!(
                "SELECT workflow_id,trigger_id,{STATE_COLUMNS} FROM workflow_trigger_state \
                 ORDER BY workflow_id,trigger_id"
            ))
            .map_err(storage)?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, state_of(row, 2)?)))
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn config(&self) -> Result<SchedulerConfig, StoreError> {
        self.read(move |db| {
            db.query_row(
                "SELECT paused,runs_per_hour,simultaneous FROM workflow_scheduler WHERE id=1",
                [],
                |row| {
                    Ok(SchedulerConfig {
                        paused: row.get::<_, i64>(0)? != 0,
                        runs_per_hour: row.get::<_, i64>(1)?.clamp(LIMITS.0, LIMITS.1) as u32,
                        simultaneous: row.get::<_, i64>(2)?.clamp(LIMITS.0, LIMITS.1) as u32,
                    })
                },
            )
            .optional()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
        .map(Option::unwrap_or_default)
    }

    async fn save_config(&self, config: &SchedulerConfig) -> Result<(), StoreError> {
        let config = config.normalized();
        self.write(move |db| {
            db.execute(
                "INSERT INTO workflow_scheduler(id,paused,runs_per_hour,simultaneous) VALUES(1,?,?,?) \
                 ON CONFLICT(id) DO UPDATE SET paused=excluded.paused,\
                 runs_per_hour=excluded.runs_per_hour,simultaneous=excluded.simultaneous",
                params![config.paused, config.runs_per_hour, config.simultaneous],
            )
            .map_err(storage)
            .map(|_| ())
        })
        .await
        .map_err(store_error)
    }
}

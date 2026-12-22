//! Adaptador SQLite del planificador de workflows
//! (`boetos_workflows::engine::scheduler::SchedulerStore`): cursores por
//! disparador y configuración (topes e interruptor).
//!
//! Guarda lo que el planificador ya decidió; no interpreta cursores.

use boetos_workflows::{
    StoreError,
    engine::scheduler::{SchedulerConfig, SchedulerStore, TriggerState},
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

const STATE_COLUMNS: &str = "version,next_fire_at,last_measurement_at,measurements,last_error,poll";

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
            db.execute(
                "INSERT INTO workflow_trigger_state(workflow_id,trigger_id,version,next_fire_at,\
                 last_measurement_at,measurements,last_error,poll) VALUES(?,?,?,?,?,?,?,?) \
                 ON CONFLICT(workflow_id,trigger_id) DO UPDATE SET version=excluded.version,\
                 next_fire_at=excluded.next_fire_at,last_measurement_at=excluded.last_measurement_at,\
                 measurements=excluded.measurements,last_error=excluded.last_error,poll=excluded.poll",
                params![
                    workflow,
                    trigger,
                    state.version,
                    state.next_fire_at,
                    state.last_measurement_at,
                    state.measurements,
                    state.last_error,
                    poll
                ],
            )
            .map_err(storage)
            .map(|_| ())
        })
        .await
        .map_err(store_error)
    }

    async fn reset_triggers(&self, workflow: &str) -> Result<(), StoreError> {
        let workflow = workflow.to_owned();
        self.write(move |db| {
            db.execute(
                "DELETE FROM workflow_trigger_state WHERE workflow_id=?",
                [workflow],
            )
            .map_err(storage)
            .map(|_| ())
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

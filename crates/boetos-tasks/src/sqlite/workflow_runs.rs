//! Adaptador SQLite del registro de ejecuciones de workflows
//! (`boetos_workflows::engine::RunStore`): runs, pasos y estado persistente.
//!
//! Guarda lo que el motor ya recortó; no decide nada sobre qué es válido.

use boetos_workflows::{
    StoreError,
    engine::{RunRecord, RunState, RunStore, StepRecord, StepState, TokenRequest, Usage},
};
use serde_json::Value;
use std::collections::BTreeMap;

use super::*;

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

fn json_of(text: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(text).map_err(|error| corrupt("JSON", &error.to_string()))
}

const RUN_COLUMNS: &str = "id,workflow_id,version,hash,trigger_kind,state,dry_run,inputs,trigger,\
output,error,started_at,ended_at,duration_ms,tokens,resumed_from";

/// Reads admissions and call charges in the same transaction. For old runs,
/// the portion without individual charges still belongs to their start time.
fn workflow_usage(db: &Connection, workflow_id: &str, since: u64) -> rusqlite::Result<Usage> {
    db.prepare_cached(
        "SELECT COUNT(*), COALESCE(SUM(r.tokens - COALESCE((
            SELECT SUM(c.tokens) FROM workflow_llm_charge c WHERE c.run_id = r.id
         ), 0)), 0) + COALESCE((
            SELECT SUM(tokens) FROM workflow_llm_charge WHERE workflow_id = ?1 AND admitted_at >= ?2
         ), 0)
         FROM workflow_run r
         WHERE r.workflow_id = ?1 AND r.dry_run = 0 AND r.state <> 'ignored' AND r.started_at >= ?2",
    )?.query_row(params![workflow_id, since], |row| {
        Ok(Usage { runs: row.get(0)?, tokens: row.get(1)? })
    })
}

fn run_of(row: &Row<'_>) -> rusqlite::Result<RunRecord> {
    let state: String = row.get(5)?;
    let inputs: String = row.get(7)?;
    let trigger: String = row.get(8)?;
    let output: String = row.get(9)?;
    Ok(RunRecord {
        id: row.get(0)?,
        workflow_id: row.get(1)?,
        version: row.get(2)?,
        hash: row.get(3)?,
        trigger_kind: row.get(4)?,
        state: RunState::parse(&state).ok_or_else(|| corrupt("estado de run", &state))?,
        dry_run: row.get::<_, i64>(6)? != 0,
        inputs: json_of(&inputs)?,
        trigger: json_of(&trigger)?,
        output: json_of(&output)?,
        error: row.get(10)?,
        started_at: row.get(11)?,
        ended_at: row.get(12)?,
        duration_ms: row.get(13)?,
        tokens: row.get(14)?,
        resumed_from: row.get(15)?,
    })
}

impl SqliteRepository {
    /// Returns only the state and start time of each workflow's newest run,
    /// with the same tie-breaker as `list_runs`. Workflows without runs are omitted.
    pub async fn latest_run_states(&self) -> Result<BTreeMap<String, (RunState, u64)>, StoreError> {
        self.read(|db| {
            db.prepare_cached(
                "SELECT workflow_id, state, started_at FROM workflow_run WHERE rowid IN (
                    SELECT (SELECT rowid FROM workflow_run WHERE workflow_id = w.id
                            ORDER BY started_at DESC, rowid DESC LIMIT 1) FROM workflow w
                 )",
            )
            .map_err(storage)?
            .query_map([], |row| {
                let state: String = row.get(1)?;
                let state =
                    RunState::parse(&state).ok_or_else(|| corrupt("estado de run", &state))?;
                Ok((row.get(0)?, (state, row.get(2)?)))
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }
}

fn step_of(row: &Row<'_>) -> rusqlite::Result<StepRecord> {
    let state: String = row.get(6)?;
    let input: String = row.get(7)?;
    let output: String = row.get(8)?;
    let ports: String = row.get(10)?;
    Ok(StepRecord {
        run_id: row.get(0)?,
        seq: row.get(1)?,
        path: row.get(2)?,
        node_id: row.get(3)?,
        node_type: row.get(4)?,
        attempt: row.get(5)?,
        state: StepState::parse(&state).ok_or_else(|| corrupt("estado de paso", &state))?,
        input: json_of(&input)?,
        output: json_of(&output)?,
        error: row.get(9)?,
        ports: serde_json::from_str(&ports)
            .map_err(|error| corrupt("puertos", &error.to_string()))?,
        started_at: row.get(11)?,
        duration_ms: row.get(12)?,
        tokens: row.get(13)?,
        untrusted: row.get::<_, i64>(14)? != 0,
        note: row.get(15)?,
        idempotency_key: row.get(16)?,
    })
}

/// Escribe el registro en la conexión o transacción `db`: inserta o actualiza según `insert`.
pub(super) fn write_run(
    db: &Connection,
    run: &RunRecord,
    insert: bool,
) -> Result<usize, RepositoryError> {
    let inputs = serde_json::to_string(&run.inputs).map_err(storage)?;
    let trigger = serde_json::to_string(&run.trigger).map_err(storage)?;
    let output = serde_json::to_string(&run.output).map_err(storage)?;
    let state = run.state.as_str();
    if insert {
        db.execute(
            &format!(
                "INSERT INTO workflow_run({RUN_COLUMNS}) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
            ),
            params![
                run.id,
                run.workflow_id,
                run.version,
                run.hash,
                run.trigger_kind,
                state,
                run.dry_run,
                inputs,
                trigger,
                output,
                run.error,
                run.started_at,
                run.ended_at,
                run.duration_ms,
                run.tokens,
                run.resumed_from
            ],
        )
        .map_err(storage)
    } else {
        db.execute(
            "UPDATE workflow_run SET state=?,output=?,error=?,started_at=?,ended_at=?,\
             duration_ms=?,tokens=CASE WHEN EXISTS (
                 SELECT 1 FROM workflow_llm_charge WHERE run_id=workflow_run.id
             ) THEN tokens ELSE ? END WHERE id=?",
            params![
                state,
                output,
                run.error,
                run.started_at,
                run.ended_at,
                run.duration_ms,
                run.tokens,
                run.id
            ],
        )
        .map_err(storage)
    }
}

#[async_trait::async_trait]
impl RunStore for SqliteRepository {
    async fn create_run(&self, run: &RunRecord) -> Result<(), StoreError> {
        let run = run.clone();
        self.write(move |db| write_run(db, &run, true).map(|_| ()))
            .await
            .map_err(store_error)
    }

    async fn update_run(&self, run: &RunRecord) -> Result<(), StoreError> {
        let run = run.clone();
        let changed = self
            .write(move |db| write_run(db, &run, false))
            .await
            .map_err(store_error)?;
        if changed == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn get_run(&self, id: &str) -> Result<Option<RunRecord>, StoreError> {
        let id = id.to_owned();
        self.read(move |db| {
            db.query_row(
                &format!("SELECT {RUN_COLUMNS} FROM workflow_run WHERE id=?"),
                [id],
                run_of,
            )
            .optional()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn list_runs(&self, workflow_id: &str, limit: u32) -> Result<Vec<RunRecord>, StoreError> {
        let workflow_id = workflow_id.to_owned();
        self.read(move |db| {
            db.prepare(&format!(
                "SELECT {RUN_COLUMNS} FROM workflow_run WHERE workflow_id=? \
                 ORDER BY started_at DESC, rowid DESC LIMIT ?"
            ))
            .map_err(storage)?
            .query_map(params![workflow_id, limit], run_of)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn append_step(&self, step: &StepRecord) -> Result<(), StoreError> {
        let step = step.clone();
        self.write(move |db| {
            let input = serde_json::to_string(&step.input).map_err(storage)?;
            let output = serde_json::to_string(&step.output).map_err(storage)?;
            let ports = serde_json::to_string(&step.ports).map_err(storage)?;
            db.execute(
                "INSERT INTO workflow_step(run_id,seq,path,node_id,node_type,attempt,state,input,\
                 output,error,ports,started_at,duration_ms,tokens,untrusted,note,idempotency_key) \
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) \
                 ON CONFLICT(run_id,path,attempt) DO UPDATE SET state=excluded.state,\
                 input=excluded.input,\
                 output=excluded.output,error=excluded.error,ports=excluded.ports,\
                 duration_ms=excluded.duration_ms,tokens=excluded.tokens,\
                 untrusted=excluded.untrusted,note=excluded.note",
                params![
                    step.run_id,
                    step.seq,
                    step.path,
                    step.node_id,
                    step.node_type,
                    step.attempt,
                    step.state.as_str(),
                    input,
                    output,
                    step.error,
                    ports,
                    step.started_at,
                    step.duration_ms,
                    step.tokens,
                    step.untrusted,
                    step.note,
                    step.idempotency_key
                ],
            )
            .map_err(storage)
            .map(|_| ())
        })
        .await
        .map_err(store_error)
    }

    async fn reserve_tokens(
        &self,
        request: TokenRequest,
    ) -> Result<Result<u32, String>, StoreError> {
        self.write(move |db| {
            let (workflow_id, run_tokens): (String, u64) = db
                .prepare_cached(
                    "SELECT workflow_id, tokens FROM workflow_run
                     WHERE id = ? AND dry_run = 0 AND state IN ('queued','running','waiting_for_human')",
                ).map_err(storage)?
                .query_row([&request.run_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(storage)?;
            let daily = workflow_usage(db, &workflow_id, request.since()).map_err(storage)?;
            let cap = match request.output_for(run_tokens, daily.tokens) {
                Ok(cap) => cap,
                Err(denial) => return Ok(Err(denial)),
            };
            let tokens = request.input + u64::from(cap);
            db.prepare_cached(
                "INSERT INTO workflow_llm_charge(id, run_id, workflow_id, admitted_at, tokens)
                 VALUES (?, ?, ?, ?, ?)",
            ).map_err(storage)?
                .execute(params![request.key, request.run_id, workflow_id, request.at, tokens])
                .map_err(storage)?;
            db.prepare_cached("UPDATE workflow_run SET tokens = ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![run_tokens + tokens, request.run_id]).map_err(storage)?;
            Ok(Ok(cap))
        }).await.map_err(store_error)
    }

    async fn settle_tokens(&self, key: &str, confirmed: u64) -> Result<(), StoreError> {
        let key = key.to_owned();
        self.write(move |db| {
            let (run_id, tokens, settled): (String, u64, bool) = db
                .prepare_cached(
                    "SELECT run_id, tokens, settled FROM workflow_llm_charge WHERE id = ?",
                )
                .map_err(storage)?
                .query_row([&key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(storage)?;
            if settled {
                return Ok(());
            }
            let refund = tokens
                .checked_sub(confirmed)
                .ok_or_else(|| storage("el proveedor excedió la reserva de tokens"))?;
            db.prepare_cached(
                "UPDATE workflow_llm_charge SET tokens = ?, settled = 1 WHERE id = ?",
            )
            .map_err(storage)?
            .execute(params![confirmed, key])
            .map_err(storage)?;
            db.prepare_cached("UPDATE workflow_run SET tokens = tokens - ? WHERE id = ?")
                .map_err(storage)?
                .execute(params![refund, run_id])
                .map_err(storage)?;
            Ok(())
        })
        .await
        .map_err(store_error)
    }

    async fn steps(&self, run_id: &str) -> Result<Vec<StepRecord>, StoreError> {
        let run_id = run_id.to_owned();
        self.read(move |db| {
            db.prepare(
                "SELECT run_id,seq,path,node_id,node_type,attempt,state,input,output,error,ports,\
                 started_at,duration_ms,tokens,untrusted,note,idempotency_key \
                 FROM workflow_step WHERE run_id=? ORDER BY seq",
            )
            .map_err(storage)?
            .query_map([run_id], step_of)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn state_all(&self, workflow_id: &str) -> Result<BTreeMap<String, Value>, StoreError> {
        let workflow_id = workflow_id.to_owned();
        self.read(move |db| {
            let rows: Vec<(String, String)> = db
                .prepare("SELECT key,value FROM workflow_state WHERE workflow_id=?")
                .map_err(storage)?
                .query_map([workflow_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            rows.into_iter()
                .map(|(key, value)| {
                    serde_json::from_str(&value)
                        .map(|value| (key, value))
                        .map_err(storage)
                })
                .collect()
        })
        .await
        .map_err(store_error)
    }

    async fn state_set(
        &self,
        workflow_id: &str,
        key: &str,
        value: &Value,
        now: u64,
    ) -> Result<(), StoreError> {
        let workflow_id = workflow_id.to_owned();
        let key = key.to_owned();
        let value = serde_json::to_string(value).map_err(|e| StoreError::Storage(e.to_string()))?;
        self.write(move |db| {
            db.execute(
                "INSERT INTO workflow_state(workflow_id,key,value,updated_at) VALUES(?,?,?,?) \
                 ON CONFLICT(workflow_id,key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
                params![workflow_id, key, value, now],
            )
            .map_err(storage)
            .map(|_| ())
        })
        .await
        .map_err(store_error)
    }

    async fn list_waiting(&self) -> Result<Vec<RunRecord>, StoreError> {
        let ids: Vec<String> = self
            .read(|db| {
                db.prepare(
                    "SELECT id FROM workflow_run WHERE state='waiting_for_human' ORDER BY started_at",
                )
                .and_then(|mut query| {
                    query
                        .query_map([], |row| row.get(0))?
                        .collect::<Result<Vec<String>, _>>()
                })
                .map_err(storage)
            })
            .await
            .map_err(store_error)?;
        let mut runs = Vec::with_capacity(ids.len());
        for id in ids {
            runs.extend(self.get_run(&id).await?);
        }
        Ok(runs)
    }

    async fn interrupt_live(&self, now: u64) -> Result<u64, StoreError> {
        self.write(move |db| {
            db.execute(
                "UPDATE workflow_run SET state='interrupted',ended_at=? WHERE state IN ('queued','running')",
                [now],
            )
            .map_err(storage)
            .map(|changed| changed as u64)
        })
        .await
        .map_err(store_error)
    }

    async fn usage_since(&self, workflow_id: &str, since: u64) -> Result<Usage, StoreError> {
        let workflow_id = workflow_id.to_owned();
        self.read(move |db| workflow_usage(db, &workflow_id, since).map_err(storage))
            .await
            .map_err(store_error)
    }
}

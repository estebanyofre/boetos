//! Adaptador SQLite del almacén de workflows (`boetos_workflows::WorkflowStore`).
//!
//! El dominio decide qué es válido; acá solo se guarda y se lee. Cada operación
//! corre en una transacción del escritor único, y los errores de dominio
//! (`NotFound`, `InvalidTransition`, `InvalidInput`) se detectan **antes** de
//! escribir, así que nunca dejan filas a medias.

use boetos_workflows::{
    SaveWorkflow, StoreError, Workflow, WorkflowOrigin, WorkflowRecord, WorkflowStatus,
    WorkflowStore, WorkflowSummary, WorkflowVersionInfo, check_saveable,
};

use super::*;

/// Resultado de una operación: el externo es la falla de la base; el interno,
/// el desenlace de dominio.
type Outcome<T> = Result<Result<T, StoreError>, RepositoryError>;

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

fn summary_of(row: &Row<'_>) -> rusqlite::Result<WorkflowSummary> {
    let status: String = row.get(2)?;
    let origin: String = row.get(3)?;
    Ok(WorkflowSummary {
        id: row.get(0)?,
        name: row.get(1)?,
        status: WorkflowStatus::parse(&status).ok_or_else(|| corrupt("estado", &status))?,
        origin: WorkflowOrigin::parse(&origin).ok_or_else(|| corrupt("origen", &origin))?,
        current_version: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

const SUMMARY_SQL: &str =
    "SELECT id,name,status,origin,current_version,created_at,updated_at FROM workflow";

fn summary(db: &Connection, id: &str) -> Result<Option<WorkflowSummary>, RepositoryError> {
    db.query_row(&format!("{SUMMARY_SQL} WHERE id=?"), [id], summary_of)
        .optional()
        .map_err(storage)
}

fn definition_of(text: &str) -> Result<Workflow, RepositoryError> {
    serde_json::from_str(text).map_err(storage)
}

fn record(db: &Connection, id: &str) -> Result<Option<WorkflowRecord>, RepositoryError> {
    let Some(summary) = summary(db, id)? else {
        return Ok(None);
    };
    let (hash, definition): (String, String) = db
        .query_row(
            "SELECT hash,definition FROM workflow_version WHERE workflow_id=? AND version=?",
            params![id, summary.current_version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(storage)?;
    Ok(Some(WorkflowRecord {
        summary,
        hash,
        definition: definition_of(&definition)?,
    }))
}

fn save(db: &Connection, request: SaveWorkflow) -> Outcome<WorkflowRecord> {
    if let Err(error) = check_saveable(&request.definition) {
        return Ok(Err(error));
    }
    let definition = serde_json::to_string(&request.definition).map_err(storage)?;
    let hash = request.definition.content_hash();
    let id = request.definition.id.as_str();
    let author = request.author.as_str();

    let current: Option<(u32, String)> = db
        .query_row(
            "SELECT w.current_version,v.hash FROM workflow w
             JOIN workflow_version v ON v.workflow_id=w.id AND v.version=w.current_version
             WHERE w.id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage)?;

    match current {
        None => {
            db.execute(
                "INSERT INTO workflow(id,name,status,origin,current_version,created_at,updated_at)
                 VALUES(?,?,'draft',?,1,?,?)",
                params![
                    id,
                    request.definition.name,
                    author,
                    request.now,
                    request.now
                ],
            )
            .map_err(storage)?;
            insert_version(db, id, 1, &definition, &hash, author, request.now)?;
        }
        Some((version, current_hash)) if current_hash == hash => {
            // Mismo contenido: solo cambió `ui` (posiciones). No hay versión nueva
            // ni hay que volver a aprobar.
            db.execute(
                "UPDATE workflow_version SET definition=? WHERE workflow_id=? AND version=?",
                params![definition, id, version],
            )
            .map_err(storage)?;
        }
        Some((version, _)) => {
            let next = version + 1;
            insert_version(db, id, next, &definition, &hash, author, request.now)?;
            db.execute(
                "UPDATE workflow SET name=?,current_version=?,status='draft',updated_at=? WHERE id=?",
                params![request.definition.name, next, request.now, id],
            )
            .map_err(storage)?;
        }
    }
    Ok(record(db, id)?.ok_or_else(|| StoreError::Storage("el workflow desapareció".into())))
}

fn insert_version(
    db: &Connection,
    id: &str,
    version: u32,
    definition: &str,
    hash: &str,
    author: &str,
    now: u64,
) -> Result<(), RepositoryError> {
    db.execute(
        "INSERT INTO workflow_version(workflow_id,version,definition,hash,author,created_at)
         VALUES(?,?,?,?,?,?)",
        params![id, version, definition, hash, author, now],
    )
    .map_err(storage)?;
    Ok(())
}

fn set_status(db: &Connection, id: &str, to: WorkflowStatus, now: u64) -> Outcome<WorkflowSummary> {
    let Some(current) = summary(db, id)? else {
        return Ok(Err(StoreError::NotFound));
    };
    if !current.status.can_become(to) {
        return Ok(Err(StoreError::InvalidTransition {
            from: current.status,
            to,
        }));
    }
    db.execute(
        "UPDATE workflow SET status=?,updated_at=? WHERE id=?",
        params![to.as_str(), now, id],
    )
    .map_err(storage)?;
    Ok(summary(db, id)?.ok_or(StoreError::NotFound))
}

#[async_trait]
impl WorkflowStore for SqliteRepository {
    async fn save(&self, request: SaveWorkflow) -> Result<WorkflowRecord, StoreError> {
        self.write(move |db| save(db, request))
            .await
            .map_err(store_error)?
    }

    async fn get(&self, id: &str) -> Result<Option<WorkflowRecord>, StoreError> {
        let id = id.to_owned();
        self.read(move |db| record(db, &id))
            .await
            .map_err(store_error)
    }

    async fn get_version(&self, id: &str, version: u32) -> Result<Option<Workflow>, StoreError> {
        let id = id.to_owned();
        self.read(move |db| {
            db.query_row(
                "SELECT definition FROM workflow_version WHERE workflow_id=? AND version=?",
                params![id, version],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(storage)?
            .map(|text| definition_of(&text))
            .transpose()
        })
        .await
        .map_err(store_error)
    }

    async fn versions(&self, id: &str) -> Result<Vec<WorkflowVersionInfo>, StoreError> {
        let id = id.to_owned();
        self.read(move |db| {
            db.prepare(
                "SELECT version,hash,author,created_at FROM workflow_version
                 WHERE workflow_id=? ORDER BY version DESC",
            )
            .map_err(storage)?
            .query_map([id], |row| {
                let author: String = row.get(2)?;
                Ok(WorkflowVersionInfo {
                    version: row.get(0)?,
                    hash: row.get(1)?,
                    author: WorkflowOrigin::parse(&author)
                        .ok_or_else(|| corrupt("autor", &author))?,
                    created_at: row.get(3)?,
                })
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn list(&self) -> Result<Vec<WorkflowSummary>, StoreError> {
        self.read(|db| {
            db.prepare(&format!("{SUMMARY_SQL} ORDER BY lower(name),id"))
                .map_err(storage)?
                .query_map([], summary_of)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
        .map_err(store_error)
    }

    async fn set_status(
        &self,
        id: &str,
        to: WorkflowStatus,
        now: u64,
    ) -> Result<WorkflowSummary, StoreError> {
        let id = id.to_owned();
        self.write(move |db| set_status(db, &id, to, now))
            .await
            .map_err(store_error)?
    }

    async fn delete(&self, id: &str) -> Result<bool, StoreError> {
        let id = id.to_owned();
        self.write(move |db| {
            // Las versiones se van por ON DELETE CASCADE.
            let removed = db
                .execute("DELETE FROM workflow WHERE id=?", [id])
                .map_err(storage)?;
            Ok(removed > 0)
        })
        .await
        .map_err(store_error)
    }
}

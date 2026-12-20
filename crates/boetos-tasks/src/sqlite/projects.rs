//! Persistencia de proyectos y trabajos de terminal.
use super::*;
use crate::{
    CliJob, CliState, CliTool, MAX_CLI_OUTPUT_CHARS, MAX_CLI_PROMPT_CHARS, Origin, Project,
    is_project_name,
};

const JOB_SELECT: &str = "SELECT j.id,j.project_id,p.name,p.path,j.tool,j.prompt,j.state,j.origin,j.exit_code,\
    j.output,j.stalled,j.created_at,j.started_at,j.last_output_at,j.finished_at \
    FROM cli_job j JOIN project p ON p.id=j.project_id";

fn job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CliJob> {
    Ok(CliJob {
        id: r.get(0)?,
        project_id: r.get(1)?,
        project_name: r.get(2)?,
        project_path: r.get(3)?,
        tool: CliTool::parse(&r.get::<_, String>(4)?).unwrap_or(CliTool::Codex),
        prompt: r.get(5)?,
        state: CliState::parse(&r.get::<_, String>(6)?).unwrap_or(CliState::Failed),
        origin: Origin::parse(&r.get::<_, String>(7)?).unwrap_or(Origin::Agent),
        exit_code: r.get(8)?,
        output: r.get(9)?,
        stalled: r.get::<_, i64>(10)? != 0,
        created_at: r.get(11)?,
        started_at: r.get(12)?,
        last_output_at: r.get(13)?,
        finished_at: r.get(14)?,
    })
}

/// Conserva solo los últimos `max` caracteres.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(max)).collect()
}

impl SqliteRepository {
    /// Registra un proyecto. `path` debe venir ya validado y canonizado por el
    /// host. `InvalidInput` por nombre inválido; `RequestConflict` si el
    /// nombre o la carpeta ya están registrados.
    pub async fn create_project(
        &self,
        name: String,
        path: String,
        now: u64,
    ) -> Result<Project, RepositoryError> {
        if !is_project_name(&name) || path.trim().is_empty() || path.contains('\0') {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let id = uuid::Uuid::new_v4().to_string();
            let inserted = db
                .execute(
                    "INSERT INTO project(id,name,path,created_at) VALUES(?,?,?,?) ON CONFLICT DO NOTHING",
                    params![id, name.trim(), path, now],
                )
                .map_err(storage)?;
            if inserted == 0 {
                return Err(RepositoryError::RequestConflict);
            }
            Ok(Project {
                id,
                name: name.trim().to_owned(),
                path,
                created_at: now,
            })
        })
        .await
    }

    /// Proyectos por nombre.
    pub async fn projects(&self) -> Result<Vec<Project>, RepositoryError> {
        self.read(|db| {
            db.prepare("SELECT id,name,path,created_at FROM project ORDER BY lower(name)")
                .map_err(storage)?
                .query_map([], |r| {
                    Ok(Project {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        path: r.get(2)?,
                        created_at: r.get(3)?,
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Quita un proyecto y sus trabajos (la carpeta no se toca).
    pub async fn delete_project(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            if db
                .execute("DELETE FROM project WHERE id=?", [&id])
                .map_err(storage)?
                == 0
            {
                Err(RepositoryError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    /// Crea un trabajo: de la persona, en cola; de un agente, pendiente de
    /// aprobación. `InvalidInput` por pedido vacío o demasiado largo;
    /// `NotFound` si el proyecto no existe.
    pub async fn create_cli_job(
        &self,
        project_id: String,
        tool: CliTool,
        prompt: String,
        origin: Origin,
        now: u64,
    ) -> Result<CliJob, RepositoryError> {
        if prompt.trim().is_empty()
            || prompt.chars().count() > MAX_CLI_PROMPT_CHARS
            || prompt.contains('\0')
        {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let id = uuid::Uuid::new_v4().to_string();
            let state = if origin == Origin::User {
                "queued"
            } else {
                "pending"
            };
            db.execute(
                "INSERT INTO cli_job(id,project_id,tool,prompt,state,origin,created_at) VALUES(?,?,?,?,?,?,?)",
                params![id, project_id, tool.as_str(), prompt, state, origin.as_str(), now],
            )
            .map_err(|_| RepositoryError::NotFound)?;
            db.query_row(&format!("{JOB_SELECT} WHERE j.id=?"), [&id], job_row)
                .map_err(storage)
        })
        .await
    }

    /// Aprueba un trabajo pendiente (pasa a la cola). `NotFound` si no estaba pendiente.
    pub async fn approve_cli_job(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let n = db
                .execute(
                    "UPDATE cli_job SET state='queued' WHERE id=? AND state='pending'",
                    [&id],
                )
                .map_err(storage)?;
            if n == 0 {
                Err(RepositoryError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    /// Un trabajo por id.
    pub async fn cli_job(&self, id: String) -> Result<CliJob, RepositoryError> {
        self.read(move |db| {
            db.query_row(&format!("{JOB_SELECT} WHERE j.id=?"), [&id], job_row)
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)
        })
        .await
    }

    /// Los `limit` trabajos más recientes (los vivos primero).
    pub async fn cli_jobs(&self, limit: u32) -> Result<Vec<CliJob>, RepositoryError> {
        self.read(move |db| {
            db.prepare(&format!(
                "{JOB_SELECT} ORDER BY j.state IN('pending','queued','running') DESC, j.created_at DESC, j.rowid DESC LIMIT ?"
            ))
            .map_err(storage)?
            .query_map([limit.min(100)], job_row)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Pasa un trabajo en cola a `running`; `false` si ya no estaba en cola.
    pub async fn start_cli_job(&self, id: String, now: u64) -> Result<bool, RepositoryError> {
        self.write(move |db| {
            Ok(db
                .execute(
                    "UPDATE cli_job SET state='running',started_at=?,last_output_at=? WHERE id=? AND state='queued'",
                    params![now, now, id],
                )
                .map_err(storage)?
                > 0)
        })
        .await
    }

    /// Agrega salida a un trabajo en curso (se conserva la cola de
    /// [`MAX_CLI_OUTPUT_CHARS`]), marca el instante y levanta el aviso de
    /// inactividad. Devuelve `false` si ya terminó.
    pub async fn append_cli_output(
        &self,
        id: String,
        chunk: String,
        now: u64,
    ) -> Result<bool, RepositoryError> {
        self.write(move |db| {
            let current: Option<String> = db
                .query_row(
                    "SELECT output FROM cli_job WHERE id=? AND state='running'",
                    [&id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(storage)?;
            let Some(current) = current else {
                return Ok(false);
            };
            let joined = tail(&format!("{current}{chunk}"), MAX_CLI_OUTPUT_CHARS);
            db.execute(
                "UPDATE cli_job SET output=?,last_output_at=?,stalled=0 WHERE id=?",
                params![joined, now, id],
            )
            .map_err(storage)?;
            Ok(true)
        })
        .await
    }

    /// Marca como detenidos (sin salida desde hace `quiet_secs`) los trabajos
    /// en curso que todavía no estaban marcados; devuelve esos trabajos.
    pub async fn mark_stalled_cli_jobs(
        &self,
        quiet_secs: u64,
        now: u64,
    ) -> Result<Vec<CliJob>, RepositoryError> {
        self.write(move |db| {
            let ids: Vec<String> = db
                .prepare(
                    "SELECT id FROM cli_job WHERE state='running' AND stalled=0 AND last_output_at<=?",
                )
                .map_err(storage)?
                .query_map([now.saturating_sub(quiet_secs)], |r| r.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            let mut jobs = Vec::new();
            for id in ids {
                db.execute("UPDATE cli_job SET stalled=1 WHERE id=?", [&id])
                    .map_err(storage)?;
                jobs.push(
                    db.query_row(&format!("{JOB_SELECT} WHERE j.id=?"), [&id], job_row)
                        .map_err(storage)?,
                );
            }
            Ok(jobs)
        })
        .await
    }

    /// Cierra un trabajo vivo (en cola, pendiente o en curso). Devuelve el
    /// trabajo actualizado, o `None` si ya estaba cerrado (el primero gana).
    pub async fn finish_cli_job(
        &self,
        id: String,
        state: CliState,
        exit_code: Option<i32>,
        now: u64,
    ) -> Result<Option<CliJob>, RepositoryError> {
        if !state.is_terminal() {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let n = db
                .execute(
                    "UPDATE cli_job SET state=?,exit_code=?,finished_at=?
                     WHERE id=? AND state IN('pending','queued','running')",
                    params![state.as_str(), exit_code, now, id],
                )
                .map_err(storage)?;
            if n == 0 {
                return Ok(None);
            }
            db.query_row(&format!("{JOB_SELECT} WHERE j.id=?"), [&id], job_row)
                .map(Some)
                .map_err(storage)
        })
        .await
    }

    /// Falla los trabajos que quedaron en curso al cerrar la app; devuelve cuántos.
    pub async fn fail_interrupted_cli_jobs(&self, now: u64) -> Result<usize, RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE cli_job SET state='failed',finished_at=? WHERE state IN('queued','running')",
                [now],
            )
            .map_err(storage)
        })
        .await
    }
}

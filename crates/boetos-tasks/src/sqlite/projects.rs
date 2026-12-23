//! Persistencia de proyectos.
use super::*;
use crate::{Project, is_project_name};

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

    /// Quita un proyecto (la carpeta no se toca).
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
}

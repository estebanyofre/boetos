//! Persistencia de la memoria del agente.
use super::*;
use crate::{
    DAY_SECS, MIN_KEEP_DAYS, Memory, MemoryCategory, MemoryDraft, MemoryLink, Origin, is_relation,
};

const SELECT: &str = "SELECT id,category,title,content,origin,source_conversation_id,created_at,expires_at FROM memory_item";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get(0)?,
        category: MemoryCategory::parse(&r.get::<_, String>(1)?).unwrap_or(MemoryCategory::Other),
        title: r.get(2)?,
        content: r.get(3)?,
        origin: Origin::parse(&r.get::<_, String>(4)?).unwrap_or(Origin::Agent),
        source_conversation_id: r.get(5)?,
        created_at: r.get(6)?,
        expires_at: r.get(7)?,
    })
}

/// Escapa `%`, `_` y `\` para un `LIKE ... ESCAPE '\'`.
fn like(text: &str) -> String {
    let mut out = String::from("%");
    for c in text.trim().chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl SqliteRepository {
    /// Guarda una memoria. El vencimiento es `now + keep_days` días, o ninguno.
    ///
    /// # Errores
    /// `InvalidInput` por texto fuera de límites o `keep_days` menor que la vida mínima.
    pub async fn create_memory(
        &self,
        draft: MemoryDraft,
        origin: Origin,
        now: u64,
    ) -> Result<Memory, RepositoryError> {
        if !draft.is_valid() {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let id = uuid::Uuid::new_v4().to_string();
            let expires = draft.keep_days.map(|d| now + u64::from(d) * DAY_SECS);
            db.execute(
                "INSERT INTO memory_item(id,category,title,content,origin,source_conversation_id,created_at,expires_at)
                 VALUES(?,?,?,?,?,?,?,?)",
                params![
                    id,
                    draft.category.as_str(),
                    draft.title.trim(),
                    draft.content.trim(),
                    origin.as_str(),
                    draft.source_conversation_id,
                    now,
                    expires
                ],
            )
            .map_err(storage)?;
            db.query_row(&format!("{SELECT} WHERE id=?"), [&id], row).map_err(storage)
        })
        .await
    }

    /// Memorias vigentes (no vencidas a `now`), las más nuevas primero. Filtra
    /// por categoría y por texto en título o contenido si se indican.
    pub async fn memories(
        &self,
        category: Option<MemoryCategory>,
        query: Option<String>,
        limit: u32,
        now: u64,
    ) -> Result<Vec<Memory>, RepositoryError> {
        self.read(move |db| {
            let pattern = query.as_deref().filter(|q| !q.trim().is_empty()).map(like);
            db.prepare(&format!(
                "{SELECT} WHERE (expires_at IS NULL OR expires_at>?)
                 AND (?2 IS NULL OR category=?2)
                 AND (?3 IS NULL OR title LIKE ?3 ESCAPE '\\' OR content LIKE ?3 ESCAPE '\\')
                 ORDER BY created_at DESC, id LIMIT ?4"
            ))
            .map_err(storage)?
            .query_map(
                params![now, category.map(|c| c.as_str()), pattern, limit],
                row,
            )
            .map_err(storage)?
            .collect::<Result<_, _>>()
            .map_err(storage)
        })
        .await
    }

    /// Una memoria vigente por id. `NotFound` si no existe o ya venció.
    pub async fn memory(&self, id: String, now: u64) -> Result<Memory, RepositoryError> {
        self.read(move |db| {
            db.query_row(
                &format!("{SELECT} WHERE id=? AND (expires_at IS NULL OR expires_at>?)"),
                params![id, now],
                row,
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => RepositoryError::NotFound,
                other => storage(other),
            })
        })
        .await
    }

    /// Cambia cuánto vive una memoria: `keep_days` cuenta desde su creación y
    /// no puede ser menor que la vida mínima; `None` la hace permanente.
    ///
    /// # Errores
    /// `InvalidInput` por menos de la vida mínima; `NotFound` si no existe.
    pub async fn set_memory_keep(
        &self,
        id: String,
        keep_days: Option<u32>,
    ) -> Result<(), RepositoryError> {
        if keep_days.is_some_and(|d| d < MIN_KEEP_DAYS) {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let changed = db
                .execute(
                    "UPDATE memory_item SET expires_at=CASE WHEN ?1 IS NULL THEN NULL ELSE created_at+?1*86400 END WHERE id=?2",
                    params![keep_days, id],
                )
                .map_err(storage)?;
            if changed == 0 { Err(RepositoryError::NotFound) } else { Ok(()) }
        })
        .await
    }

    /// Borra una memoria y sus relaciones. La persona puede borrar siempre; un
    /// agente solo si ya cumplió la vida mínima.
    ///
    /// # Errores
    /// `InvalidInput` si un agente intenta borrar una memoria con menos de 30
    /// días; `NotFound` si no existe.
    pub async fn delete_memory(
        &self,
        id: String,
        by: Origin,
        now: u64,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let created: u64 = db
                .query_row(
                    "SELECT created_at FROM memory_item WHERE id=?",
                    [&id],
                    |r| r.get(0),
                )
                .map_err(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => RepositoryError::NotFound,
                    other => storage(other),
                })?;
            if by == Origin::Agent && now < created + u64::from(MIN_KEEP_DAYS) * DAY_SECS {
                return Err(RepositoryError::InvalidInput);
            }
            db.execute(
                "DELETE FROM memory_link WHERE from_id=?1 OR to_id=?1",
                [&id],
            )
            .map_err(storage)?;
            db.execute("DELETE FROM memory_item WHERE id=?", [&id])
                .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Borra las memorias vencidas y devuelve cuántas fueron.
    pub async fn purge_expired_memories(&self, now: u64) -> Result<usize, RepositoryError> {
        self.write(move |db| {
            db.execute(
                "DELETE FROM memory_link WHERE from_id IN(SELECT id FROM memory_item WHERE expires_at<=?1)
                 OR to_id IN(SELECT id FROM memory_item WHERE expires_at<=?1)",
                [now],
            )
            .map_err(storage)?;
            db.execute("DELETE FROM memory_item WHERE expires_at<=?", [now]).map_err(storage)
        })
        .await
    }

    /// Relaciona dos memorias vigentes (idempotente).
    ///
    /// # Errores
    /// `InvalidInput` por relación inválida o memorias iguales; `NotFound` si alguna no existe.
    pub async fn link_memories(
        &self,
        from_id: String,
        to_id: String,
        relation: String,
        now: u64,
    ) -> Result<(), RepositoryError> {
        if from_id == to_id || !is_relation(&relation) {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let found: i64 = db
                .query_row("SELECT COUNT(*) FROM memory_item WHERE id IN(?,?)", [&from_id, &to_id], |r| r.get(0))
                .map_err(storage)?;
            if found != 2 {
                return Err(RepositoryError::NotFound);
            }
            db.execute(
                "INSERT INTO memory_link(from_id,to_id,relation,created_at) VALUES(?,?,?,?) ON CONFLICT DO NOTHING",
                params![from_id, to_id, relation.trim(), now],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Quita una relación; `NotFound` si no existía.
    pub async fn unlink_memories(
        &self,
        from_id: String,
        to_id: String,
        relation: String,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let n = db
                .execute(
                    "DELETE FROM memory_link WHERE from_id=? AND to_id=? AND relation=?",
                    params![from_id, to_id, relation.trim()],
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

    /// Todas las relaciones entre memorias vigentes.
    pub async fn memory_links(&self, now: u64) -> Result<Vec<MemoryLink>, RepositoryError> {
        self.read(move |db| {
            db.prepare(
                "SELECT l.from_id,l.to_id,l.relation FROM memory_link l
                 JOIN memory_item a ON a.id=l.from_id JOIN memory_item b ON b.id=l.to_id
                 WHERE (a.expires_at IS NULL OR a.expires_at>?1) AND (b.expires_at IS NULL OR b.expires_at>?1)
                 ORDER BY l.created_at, l.from_id, l.to_id",
            )
            .map_err(storage)?
            .query_map([now], |r| Ok(MemoryLink { from_id: r.get(0)?, to_id: r.get(1)?, relation: r.get(2)? }))
            .map_err(storage)?
            .collect::<Result<_, _>>()
            .map_err(storage)
        })
        .await
    }
}

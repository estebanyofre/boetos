//! Versiones, alcance y archivado de las skills (las lecciones son skills de un agente).

use super::*;

/// Un texto anterior de una skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersion {
    pub version: u32,
    pub instructions: String,
}

/// Guarda el texto vigente antes de cambiarlo.
pub(super) fn keep_version(db: &Connection, id: &str, now: u64) -> Result<(), RepositoryError> {
    db.execute(
        "INSERT OR REPLACE INTO skill_version(item_id,version,instructions,approved,created_at)
         SELECT s.item_id, CAST(i.version AS INTEGER), s.instructions, s.approved, ?2
         FROM skill s JOIN catalog_item i ON i.id=s.item_id WHERE s.item_id=?1",
        params![id, now],
    )
    .map_err(storage)?;
    Ok(())
}

fn replace_text(
    db: &Connection,
    id: &str,
    instructions: &str,
    approved: bool,
    now: u64,
) -> Result<(), RepositoryError> {
    keep_version(db, id, now)?;
    let changed = db
        .execute(
            "UPDATE skill SET instructions=?2,approved=?3,updated_at=?4,archived=0 WHERE item_id=?1",
            params![id, instructions, approved, now],
        )
        .map_err(storage)?;
    if changed == 0 {
        return Err(RepositoryError::NotFound);
    }
    db.execute(
        "UPDATE catalog_item SET version=CAST(CAST(version AS INTEGER)+1 AS TEXT) WHERE id=?",
        [id],
    )
    .map_err(storage)?;
    Ok(())
}

impl SqliteRepository {
    /// La persona cambia el texto de una skill: queda aprobada y el anterior se conserva.
    ///
    /// # Errores
    /// `InvalidInput` con un texto fuera de límites y `NotFound` si no existe.
    pub async fn edit_skill(
        &self,
        id: String,
        instructions: String,
        now: u64,
    ) -> Result<(), RepositoryError> {
        if instructions.trim().is_empty()
            || instructions.chars().count() > crate::MAX_SKILL_CHARS
            || instructions.contains('\0')
        {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| replace_text(db, &id, &instructions, true, now))
            .await
    }

    /// Vuelve al texto (y la aprobación) de `version`. `NotFound` si no se guardó.
    pub async fn revert_skill(
        &self,
        id: String,
        version: u32,
        now: u64,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let (text, approved): (String, bool) = db
                .query_row(
                    "SELECT instructions, approved FROM skill_version WHERE item_id=? AND version=?",
                    params![id, version],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)?;
            replace_text(db, &id, &text, approved, now)
        })
        .await
    }

    /// Los textos anteriores, del más nuevo al más viejo.
    pub async fn skill_versions(&self, id: String) -> Result<Vec<SkillVersion>, RepositoryError> {
        self.read(move |db| {
            db.prepare(
                "SELECT version, instructions FROM skill_version WHERE item_id=?
                 ORDER BY version DESC LIMIT 20",
            )
            .map_err(storage)?
            .query_map([id], |row| {
                Ok(SkillVersion {
                    version: row.get(0)?,
                    instructions: row.get(1)?,
                })
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Archiva o recupera una skill: archivada no se usa y no se borra.
    pub async fn set_skill_archived(
        &self,
        id: String,
        archived: bool,
        now: u64,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let changed = db
                .execute(
                    "UPDATE skill SET archived=?2, last_used=?3 WHERE item_id=?1",
                    params![id, archived, now],
                )
                .map_err(storage)?;
            (changed > 0).then_some(()).ok_or(RepositoryError::NotFound)
        })
        .await
    }

    /// Limita dónde se usa una skill: a un proyecto o a un agente.
    pub async fn set_skill_scope(
        &self,
        id: String,
        project: Option<String>,
        agent: Option<String>,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE skill SET project_id=?2, agent_id=?3 WHERE item_id=?1",
                params![id, project, agent],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Anota que estas skills entraron en un contexto (como mucho una vez por día).
    pub async fn touch_skills(&self, ids: Vec<String>, now: u64) -> Result<(), RepositoryError> {
        self.write(move |db| {
            for id in ids {
                db.execute(
                    "UPDATE skill SET last_used=?2 WHERE item_id=?1 AND coalesce(last_used,0) < ?2 - 86400",
                    params![id, now],
                )
                .map_err(storage)?;
            }
            Ok(())
        })
        .await
    }

    /// Archiva las aprendidas que nadie usa desde `before`. Las de la persona no se tocan.
    pub async fn archive_unused_skills(&self, before: u64) -> Result<usize, RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE skill SET archived=1 WHERE origin='agent' AND archived=0
                 AND coalesce(last_used, updated_at) < ?",
                [before],
            )
            .map_err(storage)
        })
        .await
    }
}

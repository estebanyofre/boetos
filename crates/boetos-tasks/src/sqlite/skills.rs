//! Skills de solo instrucciones. Un texto asignado a un perfil se suma a su
//! contexto; nunca se interpreta como código ni amplía permisos.
use super::*;
use crate::CatalogKind;

/// Tope de caracteres de las instrucciones de una skill.
pub const MAX_SKILL_CHARS: usize = 20_000;

/// Una skill asignada a un perfil, lista para componer su contexto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillContext {
    /// Identificador del ítem de catálogo.
    pub id: String,
    /// Nombre para mostrar.
    pub name: String,
    /// Instrucciones, tal como se guardaron.
    pub instructions: String,
    /// Quién la creó.
    pub origin: crate::Origin,
    /// Sin aprobar no se inyecta en ningún contexto.
    pub approved: bool,
}

fn skill_origin(value: String) -> crate::Origin {
    crate::Origin::parse(&value).unwrap_or(crate::Origin::Agent)
}

impl SqliteRepository {
    /// Instala una skill: ítem de catálogo de clase `Skill` más su texto, en
    /// una sola transacción. `instructions` no puede estar vacía, superar
    /// [`MAX_SKILL_CHARS`] ni contener NUL; `now` son segundos Unix del host.
    ///
    /// # Errores
    /// `InvalidInput` (clase, ítem o texto inválidos) y `RequestConflict` (id
    /// ya registrado). No deja filas parciales.
    pub async fn install_skill(
        &self,
        item: CatalogItem,
        instructions: String,
        now: u64,
    ) -> Result<(), RepositoryError> {
        validate_item(&item)?;
        if item.kind != CatalogKind::Skill
            || instructions.trim().is_empty()
            || instructions.chars().count() > MAX_SKILL_CHARS
            || instructions.contains('\0')
        {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let inserted = db
                .execute(
                    "INSERT INTO catalog_item(id,name,kind,version,read_only) VALUES(?,?,'skill',?,1)
                     ON CONFLICT(id) DO NOTHING",
                    params![item.id, item.name, item.version],
                )
                .map_err(storage)?;
            if inserted == 0 {
                return Err(RepositoryError::RequestConflict);
            }
            db.execute(
                "INSERT INTO skill(item_id,instructions,updated_at) VALUES(?,?,?)",
                params![item.id, instructions, now],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Da de baja una skill y sus asignaciones.
    ///
    /// # Errores
    /// `NotFound` si el id no es una skill instalada.
    pub async fn remove_skill(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let removed = db
                .execute(
                    "DELETE FROM catalog_item WHERE id=? AND id IN (SELECT item_id FROM skill)",
                    [id],
                )
                .map_err(storage)?;
            if removed == 0 {
                return Err(RepositoryError::NotFound);
            }
            db.execute(
                "DELETE FROM catalog_assignment WHERE item_id NOT IN (SELECT id FROM catalog_item)",
                [],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Skills instaladas con su texto, ordenadas por nombre e id.
    pub async fn skills(&self) -> Result<Vec<SkillContext>, RepositoryError> {
        self.read(|db| {
            db.prepare(
                "SELECT i.id,i.name,s.instructions,s.origin,s.approved FROM skill s JOIN catalog_item i ON i.id=s.item_id
                 ORDER BY i.name,i.id",
            )
            .map_err(storage)?
            .query_map([], |r| {
                Ok(SkillContext { id: r.get(0)?, name: r.get(1)?, instructions: r.get(2)?, origin: skill_origin(r.get::<_, String>(3)?), approved: r.get::<_, i64>(4)? != 0 })
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Skills efectivas de un perfil en `now` (segundos Unix del host).
    ///
    /// La asignación se consulta en el momento: un perfil vencido, desconocido
    /// o con la skill revocada no devuelve nada. Un perfil inexistente o
    /// vencido responde `NotFound` o `InvalidInput`, igual que el catálogo.
    pub async fn skill_context(
        &self,
        profile_id: &str,
        now: u64,
    ) -> Result<Vec<SkillContext>, RepositoryError> {
        let profile_id = profile_id.to_owned();
        self.read(move |db| {
            ensure_profile_holder(db, &profile_id, now)?;
            db.prepare(
                "SELECT i.id,i.name,s.instructions,s.origin,s.approved FROM catalog_assignment a
                 JOIN skill s ON s.item_id=a.item_id JOIN catalog_item i ON i.id=a.item_id
                 WHERE a.profile_id=? AND s.approved=1 ORDER BY i.name,i.id",
            )
            .map_err(storage)?
            .query_map([&profile_id], |r| {
                Ok(SkillContext {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    instructions: r.get(2)?,
                    origin: skill_origin(r.get::<_, String>(3)?),
                    approved: r.get::<_, i64>(4)? != 0,
                })
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }
}

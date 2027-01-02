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
    /// Archivada: no se usa, pero se conserva.
    pub archived: bool,
    /// Proyecto o agente al que se limita; ambos vacíos, en todos.
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
}

/// Qué hizo [`SqliteRepository::save_agent_skill`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedSkill {
    /// No había una con ese nombre; queda sin aprobar.
    Created(String),
    /// Reemplazó el texto de una existente, que vuelve a quedar sin aprobar.
    Updated(String),
    /// Ya decía exactamente eso; no se tocó (tampoco su aprobación).
    Unchanged(String),
}

impl SavedSkill {
    /// Id del ítem de catálogo.
    pub fn id(&self) -> &str {
        match self {
            Self::Created(id) | Self::Updated(id) | Self::Unchanged(id) => id,
        }
    }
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

    /// Guarda la skill de un agente: la crea o, si ya hay una suya con ese nombre (sin
    /// distinguir mayúsculas), reemplaza su texto. Existe para que un agente corrija lo que
    /// aprendió en vez de acumular versiones.
    ///
    /// `instructions` sigue los límites de [`install_skill`](Self::install_skill) y `name`
    /// admite hasta 80 caracteres sin controles. Un texto nuevo queda sin aprobar: quien
    /// llama decide si corresponde aprobarlo.
    ///
    /// # Errores
    /// `InvalidInput` por nombre o texto fuera de límites; `RequestConflict` si el nombre es
    /// de una skill de la persona, que un agente no puede cambiar.
    pub async fn save_agent_skill(
        &self,
        name: String,
        instructions: String,
        now: u64,
    ) -> Result<SavedSkill, RepositoryError> {
        let name = name.trim().to_owned();
        let same = name.to_lowercase();
        let matching: Vec<_> = self
            .skills()
            .await?
            .into_iter()
            .filter(|s| s.name.to_lowercase() == same)
            .collect();
        let Some(found) = matching.iter().find(|s| s.origin == crate::Origin::Agent) else {
            if !matching.is_empty() {
                return Err(RepositoryError::RequestConflict);
            }
            return self
                .propose_skill(name, instructions, crate::Origin::Agent, now)
                .await
                .map(SavedSkill::Created);
        };
        if found.instructions == instructions {
            return Ok(SavedSkill::Unchanged(found.id.clone()));
        }
        if instructions.trim().is_empty()
            || instructions.chars().count() > MAX_SKILL_CHARS
            || instructions.contains('\0')
        {
            return Err(RepositoryError::InvalidInput);
        }
        let id = found.id.clone();
        self.write(move |db| {
            lessons::keep_version(db, &id, now)?;
            let changed = db
                .execute(
                    "UPDATE skill SET instructions=?,updated_at=?,approved=0,archived=0
                     WHERE item_id=? AND origin='agent'",
                    params![instructions, now, id],
                )
                .map_err(storage)?;
            if changed == 0 {
                return Err(RepositoryError::NotFound);
            }
            db.execute(
                "UPDATE catalog_item SET version=CAST(CAST(version AS INTEGER)+1 AS TEXT) WHERE id=?",
                [&id],
            )
            .map_err(storage)?;
            Ok(SavedSkill::Updated(id))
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
                "SELECT i.id,i.name,s.instructions,s.origin,s.approved,s.archived,s.project_id,s.agent_id FROM skill s JOIN catalog_item i ON i.id=s.item_id
                 ORDER BY i.name,i.id",
            )
            .map_err(storage)?
            .query_map([], |r| {
                Ok(SkillContext { id: r.get(0)?, name: r.get(1)?, instructions: r.get(2)?, origin: skill_origin(r.get::<_, String>(3)?), approved: r.get::<_, i64>(4)? != 0, archived: r.get(5)?, project_id: r.get(6)?, agent_id: r.get(7)? })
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
                "SELECT i.id,i.name,s.instructions,s.origin,s.approved,s.archived,s.project_id,s.agent_id FROM catalog_assignment a
                 JOIN skill s ON s.item_id=a.item_id JOIN catalog_item i ON i.id=a.item_id
                 WHERE a.profile_id=? AND s.approved=1 AND s.archived=0 ORDER BY i.name,i.id",
            )
            .map_err(storage)?
            .query_map([&profile_id], |r| {
                Ok(SkillContext {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    instructions: r.get(2)?,
                    origin: skill_origin(r.get::<_, String>(3)?),
                    approved: r.get::<_, i64>(4)? != 0, archived: r.get(5)?, project_id: r.get(6)?, agent_id: r.get(7)?,
                })
            })
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }
}

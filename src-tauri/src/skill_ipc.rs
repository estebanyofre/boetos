//! Administración de skills de solo instrucciones (solo panel).
//!
//! Una skill es texto que se suma al contexto del perfil al que se asigna: no
//! contiene código ni concede permisos. Los identificadores los genera el host.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use boetos_tasks::{CatalogItem, CatalogKind, MAX_SKILL_CHARS, RepositoryError, SqliteRepository};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use uuid::Uuid;

use crate::contract::{PANEL_LABEL, SkillAction, SkillVersionView, SkillView};

type Reply<T> = Result<T, &'static str>;

const MAX_NAME_CHARS: usize = 100;

/// Estado del módulo: el repositorio compartido.
pub struct SkillService {
    db: Arc<SqliteRepository>,
}

/// Registra el servicio.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(SkillService { db });
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Segunda barrera además de la capability: la etiqueta proviene de Tauri.
fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

fn storage(error: RepositoryError) -> &'static str {
    match error {
        RepositoryError::InvalidInput => "invalid",
        RepositoryError::NotFound => "not_found",
        _ => "storage",
    }
}

impl SkillService {
    async fn views(&self) -> Reply<Vec<SkillView>> {
        let mut views = Vec::new();
        for s in self.db.skills().await.map_err(storage)? {
            let versions = self
                .db
                .skill_versions(s.id.clone())
                .await
                .map_err(storage)?;
            views.push(SkillView {
                id: s.id,
                name: s.name,
                instructions: s.instructions,
                origin: s.origin.as_str().into(),
                approved: s.approved,
                archived: s.archived,
                versions: versions
                    .into_iter()
                    .map(|v| SkillVersionView {
                        version: v.version,
                        instructions: v.instructions,
                    })
                    .collect(),
            });
        }
        Ok(views)
    }

    /// Aplica la operación y devuelve las skills vigentes.
    async fn manage(&self, request: SkillAction) -> Reply<Vec<SkillView>> {
        match request {
            SkillAction::List => {}
            SkillAction::Install { name, instructions } => {
                let name = name.trim().to_owned();
                if name.is_empty()
                    || name.chars().count() > MAX_NAME_CHARS
                    || name.chars().any(char::is_control)
                    || instructions.chars().count() > MAX_SKILL_CHARS
                {
                    return Err("invalid");
                }
                let now = unix_now();
                let item = CatalogItem {
                    id: format!("skill-{}", Uuid::new_v4()),
                    name,
                    kind: CatalogKind::Skill,
                    version: "1".into(),
                    read_only: true,
                };
                self.db
                    .install_skill(item, instructions, now)
                    .await
                    .map_err(storage)?;
            }
            SkillAction::Approve { id } => self.db.approve_skill(id).await.map_err(storage)?,
            SkillAction::Remove { id } => self.db.remove_skill(id).await.map_err(storage)?,
            SkillAction::Edit { id, instructions } => self
                .db
                .edit_skill(id, instructions, unix_now())
                .await
                .map_err(storage)?,
            SkillAction::Revert { id, version } => self
                .db
                .revert_skill(id, version, unix_now())
                .await
                .map_err(storage)?,
            SkillAction::Restore { id } => self
                .db
                .set_skill_archived(id, false, unix_now())
                .await
                .map_err(storage)?,
        }
        self.views().await
    }
}

/// Lista, instala o elimina skills y devuelve las vigentes.
#[tauri::command]
pub async fn skill_manage(
    window: WebviewWindow,
    service: State<'_, SkillService>,
    request: SkillAction,
) -> Reply<Vec<SkillView>> {
    panel(window.label())?;
    service.manage(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn service() -> (SkillService, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("boetos-skill-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = SqliteRepository::open(&dir.join("t.db")).await.unwrap();
        (SkillService { db: Arc::new(db) }, dir)
    }

    fn install(name: &str, text: &str) -> SkillAction {
        SkillAction::Install {
            name: name.into(),
            instructions: text.into(),
        }
    }

    #[test]
    fn only_the_panel_may_manage() {
        assert!(panel("avatar").is_err());
        assert!(panel("panel").is_ok());
    }

    #[tokio::test]
    async fn install_lists_and_removes_with_host_generated_ids() {
        let (service, _dir) = service().await;
        let views = service
            .manage(install("  Estilo ", "Sé breve."))
            .await
            .unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].name, "Estilo");
        assert!(views[0].id.starts_with("skill-"));
        let id = views[0].id.clone();
        assert_eq!(service.manage(SkillAction::List).await.unwrap().len(), 1);
        assert_eq!(
            service
                .manage(SkillAction::Remove { id: id.clone() })
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            service
                .manage(SkillAction::Remove { id })
                .await
                .unwrap_err(),
            "not_found"
        );
    }

    #[tokio::test]
    async fn invalid_names_and_texts_are_rejected_without_rows() {
        let (service, _dir) = service().await;
        for (name, text) in [("", "x"), ("a\nb", "x"), ("ok", "   ")] {
            assert_eq!(
                service.manage(install(name, text)).await.unwrap_err(),
                "invalid"
            );
        }
        let long = "x".repeat(MAX_SKILL_CHARS + 1);
        assert_eq!(
            service.manage(install("ok", &long)).await.unwrap_err(),
            "invalid"
        );
        assert_eq!(
            service
                .manage(install(&"n".repeat(101), "x"))
                .await
                .unwrap_err(),
            "invalid"
        );
        assert!(service.manage(SkillAction::List).await.unwrap().is_empty());
    }
}

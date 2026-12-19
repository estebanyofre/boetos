//! Memoria persistente: ver, agregar a mano, cambiar la duración, relacionar y borrar (solo panel).

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use boetos_tasks::{
    Memory, MemoryCategory, MemoryDraft, MemoryLink, Origin, RepositoryError, SqliteRepository,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::contract::{MemoryAction, MemoryBoard, MemoryLinkView, MemoryView, PANEL_LABEL};

type Reply<T> = Result<T, &'static str>;

/// Memorias que se envían al panel de una vez.
const BOARD_LIMIT: u32 = 500;

/// Estado del módulo: el repositorio compartido.
pub struct MemoryService {
    db: Arc<SqliteRepository>,
}

/// Registra el servicio.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(MemoryService { db });
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Segunda barrera además de la capability.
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

fn view(memory: Memory) -> MemoryView {
    MemoryView {
        id: memory.id,
        category: memory.category.as_str().into(),
        title: memory.title,
        content: memory.content,
        origin: memory.origin.as_str().into(),
        source_conversation_id: memory.source_conversation_id,
        created_at: memory.created_at,
        expires_at: memory.expires_at,
    }
}

fn link_view(link: MemoryLink) -> MemoryLinkView {
    MemoryLinkView {
        from_id: link.from_id,
        to_id: link.to_id,
        relation: link.relation,
    }
}

impl MemoryService {
    async fn board(&self) -> Reply<MemoryBoard> {
        let at = now();
        Ok(MemoryBoard {
            items: self
                .db
                .memories(None, None, BOARD_LIMIT, at)
                .await
                .map_err(storage)?
                .into_iter()
                .map(view)
                .collect(),
            links: self
                .db
                .memory_links(at)
                .await
                .map_err(storage)?
                .into_iter()
                .map(link_view)
                .collect(),
        })
    }

    /// Aplica la operación y devuelve el tablero vigente. Lo agregado a mano
    /// no tiene conversación de origen.
    async fn manage(&self, request: MemoryAction) -> Reply<MemoryBoard> {
        let at = now();
        match request {
            MemoryAction::List => {
                self.db.purge_expired_memories(at).await.map_err(storage)?;
            }
            MemoryAction::Add {
                category,
                title,
                content,
                keep_days,
            } => {
                let category = MemoryCategory::parse(&category).ok_or("invalid")?;
                let draft = MemoryDraft {
                    category,
                    title,
                    content,
                    keep_days,
                    source_conversation_id: None,
                };
                self.db
                    .create_memory(draft, Origin::User, at)
                    .await
                    .map_err(storage)?;
            }
            MemoryAction::SetKeep { id, keep_days } => {
                self.db
                    .set_memory_keep(id, keep_days)
                    .await
                    .map_err(storage)?;
            }
            MemoryAction::Remove { id } => {
                self.db
                    .delete_memory(id, Origin::User, at)
                    .await
                    .map_err(storage)?;
            }
            MemoryAction::Link {
                from_id,
                to_id,
                relation,
            } => {
                self.db
                    .link_memories(from_id, to_id, relation, at)
                    .await
                    .map_err(storage)?;
            }
            MemoryAction::Unlink {
                from_id,
                to_id,
                relation,
            } => {
                self.db
                    .unlink_memories(from_id, to_id, relation)
                    .await
                    .map_err(storage)?;
            }
        }
        self.board().await
    }
}

/// Lista o modifica la memoria y devuelve las memorias vigentes con sus relaciones.
#[tauri::command]
pub async fn memory_manage(
    window: WebviewWindow,
    service: State<'_, MemoryService>,
    request: MemoryAction,
) -> Reply<MemoryBoard> {
    panel(window.label())?;
    service.manage(request).await
}

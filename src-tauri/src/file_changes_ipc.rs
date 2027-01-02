//! Ver, deshacer y rehacer lo que el agente cambió en los archivos de un proyecto
//! ([ADR-0027](../../Docs/adr/0027-deshacer-cambios-del-agente-en-archivos.md)). Solo el panel:
//! ni el teléfono ni el agente pueden restaurar.

use std::sync::Arc;

use boetos_tasks::{ChangeKind, ChangeSet, CopyError, FileCopies, OnConflict, Restore, SetState};
use tauri::{State, WebviewWindow};

use crate::{
    chat_ipc::ChatService,
    contract::{
        FileChangeKind, FileChangeView, FileConflictMode, FileRestoreView, FileSetState,
        FileSetView, PANEL_LABEL,
    },
    orchestrator::Orchestrator,
};

type Reply<T> = Result<T, &'static str>;

fn view(set: ChangeSet) -> FileSetView {
    FileSetView {
        id: set.id,
        state: match set.state {
            SetState::Applied => FileSetState::Applied,
            SetState::Undoing => FileSetState::Undoing,
            SetState::Undone => FileSetState::Undone,
            SetState::Redoing => FileSetState::Redoing,
        },
        command: set.command,
        files: set
            .files
            .into_iter()
            .map(|file| FileChangeView {
                path: file.path,
                change: match file.change {
                    ChangeKind::Created => FileChangeKind::Created,
                    ChangeKind::Modified => FileChangeKind::Modified,
                    ChangeKind::Deleted => FileChangeKind::Deleted,
                },
                folder: file.folder,
                unsaved: file.unsaved,
            })
            .collect(),
    }
}

fn restored(done: Restore) -> FileRestoreView {
    FileRestoreView {
        set: view(done.set),
        conflicts: done.conflicts,
        failed: done.failed,
    }
}

/// Corre `work` sobre las copias fuera del hilo asíncrono, solo para el panel.
///
/// # Errores
/// `forbidden` fuera del panel; `unavailable` sin copias; `not_found`; `storage`.
async fn with_copies<T: Send + 'static>(
    label: &str,
    orchestrator: &Orchestrator,
    work: impl FnOnce(Arc<FileCopies>) -> Result<T, CopyError> + Send + 'static,
) -> Reply<T> {
    if label != PANEL_LABEL {
        return Err("forbidden");
    }
    let copies = orchestrator.file_copies().ok_or("unavailable")?;
    tokio::task::spawn_blocking(move || work(copies))
        .await
        .map_err(|_| "storage")?
        .map_err(|error| match error {
            CopyError::NotFound => "not_found",
            CopyError::Storage => "storage",
        })
}

/// El estado actual de un conjunto de cambios.
#[tauri::command]
pub async fn get_file_changes(
    window: WebviewWindow,
    orchestrator: State<'_, Orchestrator>,
    set_id: String,
) -> Reply<FileSetView> {
    with_copies(window.label(), &orchestrator, move |copies| {
        copies.view(&set_id).map(view)
    })
    .await
}

/// La diferencia de un archivo; `None` si es binario, muy grande o no tiene copia.
#[tauri::command]
pub async fn get_file_change_diff(
    window: WebviewWindow,
    orchestrator: State<'_, Orchestrator>,
    set_id: String,
    path: String,
) -> Reply<Option<String>> {
    with_copies(window.label(), &orchestrator, move |copies| {
        copies.diff(&set_id, &path)
    })
    .await
}

/// Deshace o rehace. `busy` mientras el chat de esos cambios está respondiendo.
#[tauri::command]
pub async fn restore_file_changes(
    window: WebviewWindow,
    orchestrator: State<'_, Orchestrator>,
    chat: State<'_, ChatService>,
    set_id: String,
    redo: bool,
    mode: FileConflictMode,
) -> Reply<FileRestoreView> {
    let id = set_id.clone();
    let conversation = with_copies(window.label(), &orchestrator, move |copies| {
        copies.view(&id).map(|set| set.conversation)
    })
    .await?;
    if chat.is_responding(&conversation) {
        return Err("busy");
    }
    let on = match mode {
        FileConflictMode::Ask => OnConflict::Ask,
        FileConflictMode::Keep => OnConflict::Keep,
        FileConflictMode::Overwrite => OnConflict::Overwrite,
    };
    with_copies(window.label(), &orchestrator, move |copies| {
        copies.restore(&set_id, redo, on).map(restored)
    })
    .await
}

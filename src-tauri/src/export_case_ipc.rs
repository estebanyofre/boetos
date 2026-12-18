//! Exportación de un caso al golden set local (QUAL-06).
//!
//! Acción explícita del usuario: `preview_export_case` muestra exactamente qué
//! se copiaría y `export_case` lo escribe, sólo con `confirmed: true`, sólo
//! dentro del directorio que indicó la persona, sin sobrescribir archivos
//! existentes y sin enviar nada a ningún servicio
//! ([Seguridad](../../Docs/SECURITY_MODEL.md)). El contenido sale de la tarea ya
//! terminada: el diff tal como lo mandó el panel, lo verificable del resultado
//! (omisiones y referencias resueltas localmente) y la respuesta confirmada
//! como grabación. Nunca incluye credenciales ni metadatos con secretos.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use boetos_tasks::{Task, TaskService};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State};

use crate::{
    contract::{ExportCaseIpcError, ExportFileInfo},
    task_ipc::DesktopTasks,
};

/// Cuántos caracteres del contenido se muestran en la vista previa.
const PREVIEW_CHARS: usize = 240;
const DIFF_FILE: &str = "diff.patch";
const EXPECTED_FILE: &str = "expected.json";
const ANSWER_FILE: &str = "respuesta.json";

pub struct ExportCaseService {
    tasks: TaskService,
}

pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let tasks = app.state::<DesktopTasks>().service().clone();
    app.manage(ExportCaseService { tasks });
    Ok(())
}

/// Los bytes exactos de los tres archivos de un caso confirmado.
fn case_files(patch: &str, task: &Task) -> Result<Vec<(String, Vec<u8>)>, ExportCaseIpcError> {
    let attempt = task.attempts.last().ok_or(ExportCaseIpcError::NotFound)?;
    if attempt.state != boetos_tasks::AttemptState::Completed {
        return Err(ExportCaseIpcError::NoConfirmedResult);
    }
    let result = attempt
        .result
        .as_ref()
        .ok_or(ExportCaseIpcError::NoConfirmedResult)?;
    // Grabación reproducible de la respuesta confirmada; sólo tokens de uso,
    // nunca metadatos completos (que podrían arrastrar configuración sensible).
    let usage = match (
        attempt.metadata.input_tokens,
        attempt.metadata.output_tokens,
    ) {
        (Some(input), Some(output)) => Some(json!({
            "input_tokens": input,
            "output_tokens": output,
        })),
        _ => None,
    };
    let recording = json!({
        "fragments": [result.result.to_string()],
        "usage": usage,
    });
    let expected = json!({
        "output_schema_version": result.output_schema_version,
        "omissions": result.omissions,
        "references": result.references,
    });
    let encode =
        |value: &Value| serde_json::to_vec_pretty(value).map_err(|_| ExportCaseIpcError::Internal);
    Ok(vec![
        (DIFF_FILE.to_owned(), patch.as_bytes().to_vec()),
        (EXPECTED_FILE.to_owned(), encode(&expected)?),
        (ANSWER_FILE.to_owned(), encode(&recording)?),
    ])
}

fn to_info(name: &str, bytes: &[u8]) -> ExportFileInfo {
    let text = String::from_utf8_lossy(bytes);
    ExportFileInfo {
        name: name.to_owned(),
        size: bytes.len().try_into().unwrap_or(u32::MAX),
        preview: text.chars().take(PREVIEW_CHARS).collect(),
    }
}

async fn prepared_files(
    service: &ExportCaseService,
    patch: &str,
    task_id: &str,
) -> Result<Vec<(String, Vec<u8>)>, ExportCaseIpcError> {
    let task = service
        .tasks
        .get_task(task_id)
        .await
        .map_err(|_| ExportCaseIpcError::Internal)?
        .ok_or(ExportCaseIpcError::NotFound)?;
    case_files(patch, &task)
}

/// Escribe los archivos con `create_new`: si alguno ya existe, no se toca nada
/// y da `Conflict`. Sólo disco local; ninguna llamada de red en este módulo.
fn write_files(
    files: &[(String, Vec<u8>)],
    directory: &Path,
) -> Result<Vec<ExportFileInfo>, ExportCaseIpcError> {
    for (name, _) in files {
        if directory.join(name).exists() {
            return Err(ExportCaseIpcError::Conflict);
        }
    }
    let mut written = Vec::with_capacity(files.len());
    for (name, bytes) in files {
        let path = directory.join(name);
        // `create_new` falla si el archivo apareció entre el chequeo y ahora.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| ExportCaseIpcError::Conflict)?;
        file.write_all(bytes)
            .map_err(|_| ExportCaseIpcError::Internal)?;
        written.push(to_info(name, bytes));
    }
    Ok(written)
}

#[tauri::command]
pub async fn preview_export_case(
    service: State<'_, ExportCaseService>,
    patch: String,
    task_id: String,
) -> Result<Vec<ExportFileInfo>, ExportCaseIpcError> {
    let files = prepared_files(&service, &patch, &task_id).await?;
    Ok(files
        .iter()
        .map(|(name, bytes)| to_info(name, bytes))
        .collect())
}

#[tauri::command]
pub async fn export_case(
    service: State<'_, ExportCaseService>,
    patch: String,
    task_id: String,
    directory: String,
    confirmed: bool,
) -> Result<Vec<ExportFileInfo>, ExportCaseIpcError> {
    export_files(&service, &patch, &task_id, &directory, confirmed).await
}

/// Cuerpo del comando, separado para probarlo sin el `State` de Tauri.
async fn export_files(
    service: &ExportCaseService,
    patch: &str,
    task_id: &str,
    directory: &str,
    confirmed: bool,
) -> Result<Vec<ExportFileInfo>, ExportCaseIpcError> {
    let files = prepared_files(service, patch, task_id).await?;
    if !confirmed {
        // Sin confirmación no se escribe nada; la lista vacía lo indica.
        return Ok(Vec::new());
    }
    let directory = PathBuf::from(directory);
    if directory.as_os_str().is_empty() {
        return Err(ExportCaseIpcError::Internal);
    }
    std::fs::create_dir_all(&directory).map_err(|_| ExportCaseIpcError::Internal)?;
    write_files(&files, &directory)
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use boetos_tasks::{MemoryRepository, StartTaskInput, TaskStore, TimeLimits};

    use super::*;

    const PATCH: &str = "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-old\n+new\n";

    async fn completed_task(repository: &Arc<MemoryRepository>) -> (TaskService, String) {
        let tasks = TaskService::new(
            Arc::clone(repository) as Arc<dyn TaskStore>,
            Arc::new(boetos_tasks::SimulatedExecutor),
            TimeLimits::default(),
        );
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        for _ in 0..500 {
            let task = tasks.get_task(&started.task_id).await.unwrap().unwrap();
            if task.attempts.last().unwrap().state.is_terminal() {
                return (tasks, started.task_id);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("la tarea no terminó");
    }

    #[tokio::test]
    async fn preview_lists_the_exact_files_without_writing_anything() {
        let repository = Arc::new(MemoryRepository::default());
        let (tasks, task_id) = completed_task(&repository).await;
        let service = ExportCaseService { tasks };

        let files = prepared_files(&service, PATCH, &task_id).await.unwrap();
        let view: Vec<ExportFileInfo> = files
            .iter()
            .map(|(name, bytes)| to_info(name, bytes))
            .collect();
        assert_eq!(
            view.iter()
                .map(|file| file.name.as_str())
                .collect::<Vec<_>>(),
            [DIFF_FILE, EXPECTED_FILE, ANSWER_FILE]
        );
        assert_eq!(view[0].size as usize, PATCH.len());
        assert!(view[0].preview.starts_with("diff --git a/src/main.rs"));
        assert!(view[1].preview.contains("omissions"));
        assert!(view[2].preview.contains("fragments"));
        // La vista previa recorta, pero el tamaño es del contenido completo.
        assert!(view[1].preview.chars().count() <= view[1].size as usize);
    }

    #[tokio::test]
    async fn export_writes_the_files_only_once_and_only_when_confirmed() {
        let repository = Arc::new(MemoryRepository::default());
        let (tasks, task_id) = completed_task(&repository).await;
        let service = ExportCaseService { tasks };
        let directory =
            std::env::temp_dir().join(format!("boetos-export-{}", uuid::Uuid::new_v4()));
        let path = directory.to_str().unwrap().to_owned();

        // Sin confirmación no se escribe nada ni se crea el directorio.
        let nothing = export_files(&service, PATCH, &task_id, &path, false)
            .await
            .unwrap();
        assert!(nothing.is_empty());
        assert!(!directory.exists());

        let written = export_files(&service, PATCH, &task_id, &path, true)
            .await
            .unwrap();
        assert_eq!(written.len(), 3);
        for file in &written {
            let bytes = std::fs::read(directory.join(&file.name)).unwrap();
            assert_eq!(bytes.len() as u32, file.size);
        }
        // La respuesta quedó como grabación con el cuerpo confirmado.
        let recording: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(directory.join(ANSWER_FILE)).unwrap())
                .unwrap();
        let fragments = recording["fragments"].as_array().unwrap();
        assert_eq!(fragments.len(), 1);
        assert!(fragments[0].as_str().unwrap().contains("summary"));
        // Repetir no sobrescribe: conflicto y los archivos originales intactos.
        assert_eq!(
            export_files(&service, PATCH, &task_id, &path, true)
                .await
                .unwrap_err(),
            ExportCaseIpcError::Conflict
        );
        let after = std::fs::read(directory.join(DIFF_FILE)).unwrap();
        assert_eq!(after, PATCH.as_bytes());
        drop(service);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn unknown_or_unconfirmed_tasks_are_rejected() {
        let repository = Arc::new(MemoryRepository::default());
        let (tasks, _task_id) = completed_task(&repository).await;
        let service = ExportCaseService {
            tasks: tasks.clone(),
        };
        assert_eq!(
            prepared_files(&service, PATCH, "desconocida")
                .await
                .unwrap_err(),
            ExportCaseIpcError::NotFound
        );
        // Una tarea sin resultado confirmado (arrancada pero no terminada).
        let (executor, mut runs) = boetos_tasks::ControlledExecutor::new();
        let pending = TaskService::new(
            Arc::clone(&repository) as Arc<dyn TaskStore>,
            Arc::new(executor),
            TimeLimits::default(),
        );
        let started = pending
            .start_task("otra".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        let _keep = runs.recv().await.unwrap();
        assert_eq!(
            prepared_files(&service, PATCH, &started.task_id)
                .await
                .unwrap_err(),
            ExportCaseIpcError::NoConfirmedResult
        );
    }
}

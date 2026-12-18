//! Valoraciones del usuario sobre resultados confirmados (QUAL-06).
//!
//! Una valoración por intento: guardar de nuevo reemplaza la anterior. La
//! valoración queda local; exportar el caso al golden set es una operación
//! aparte y explícita ([Seguridad](../../Docs/SECURITY_MODEL.md)).

use std::sync::Arc;

use boetos_tasks::{
    Feedback, FeedbackRating, FeedbackRepository, NewFeedback, RepositoryError, SqliteRepository,
};
use tauri::{AppHandle, Manager, State};

use crate::contract::FeedbackIpcError;

impl From<RepositoryError> for FeedbackIpcError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::InvalidInput => Self::InvalidInput,
            RepositoryError::NotFound => Self::NotFound,
            _ => Self::Storage,
        }
    }
}

pub struct FeedbackService {
    repository: Arc<dyn FeedbackRepository>,
}

/// Mismo repositorio SQLite compartido con las tareas y las conversaciones.
pub fn setup(
    app: &AppHandle,
    repository: Arc<SqliteRepository>,
) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(FeedbackService { repository });
    Ok(())
}

impl FeedbackService {
    async fn save(&self, feedback: NewFeedback) -> Result<Feedback, FeedbackIpcError> {
        Ok(self.repository.save_feedback(&feedback).await?)
    }

    async fn for_task(&self, task_id: &str) -> Result<Vec<Feedback>, FeedbackIpcError> {
        Ok(self.repository.feedback_for_task(task_id).await?)
    }
}

#[tauri::command]
pub async fn save_feedback(
    service: State<'_, FeedbackService>,
    task_id: String,
    attempt_id: String,
    rating: FeedbackRating,
    reason: Option<String>,
) -> Result<Feedback, FeedbackIpcError> {
    service
        .save(NewFeedback {
            task_id,
            attempt_id,
            rating,
            reason,
        })
        .await
}

#[tauri::command]
pub async fn get_feedback(
    service: State<'_, FeedbackService>,
    task_id: String,
) -> Result<Vec<Feedback>, FeedbackIpcError> {
    service.for_task(&task_id).await
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use boetos_tasks::{MemoryRepository, StartTaskInput, TaskService, TaskStore, TimeLimits};

    use super::*;

    /// Un intento real terminado, para que la valoración tenga destino válido.
    async fn finished_attempt<S>(
        repository: &Arc<S>,
        retry_key: Option<&str>,
    ) -> (TaskService, String, String)
    where
        S: boetos_tasks::TaskStore + FeedbackRepository + 'static,
    {
        let tasks = TaskService::new(
            Arc::clone(repository) as Arc<dyn TaskStore>,
            Arc::new(boetos_tasks::SimulatedExecutor),
            TimeLimits::default(),
        );
        let input = StartTaskInput {
            retry_key: retry_key.map(str::to_owned),
            ..StartTaskInput::new("Resumir")
        };
        let started = tasks.start_task("solicitud".into(), input).await.unwrap();
        for _ in 0..500 {
            let task = tasks.get_task(&started.task_id).await.unwrap().unwrap();
            if task.attempts.last().unwrap().state.is_terminal() {
                return (tasks, started.task_id, started.attempt_id);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("la tarea no terminó");
    }

    #[tokio::test]
    async fn saves_replaces_and_lists_one_rating_per_attempt() {
        let repository = Arc::new(MemoryRepository::default());
        let (_, task_id, attempt_id) = finished_attempt(&repository, None).await;
        let service = FeedbackService {
            repository: Arc::clone(&repository) as Arc<dyn FeedbackRepository>,
        };

        let first = service
            .save(NewFeedback {
                task_id: task_id.clone(),
                attempt_id: attempt_id.clone(),
                rating: FeedbackRating::Down,
                reason: Some("  inventó una referencia  ".into()),
            })
            .await
            .unwrap();
        assert_eq!(first.rating, FeedbackRating::Down);
        assert_eq!(first.reason.as_deref(), Some("inventó una referencia"));

        // Reemplazo: mismo intento, una sola valoración, con la nueva razón.
        let second = service
            .save(NewFeedback {
                task_id: task_id.clone(),
                attempt_id: attempt_id.clone(),
                rating: FeedbackRating::Up,
                reason: None,
            })
            .await
            .unwrap();
        assert_eq!(second.rating, FeedbackRating::Up);
        assert_eq!(second.reason, None);
        assert_eq!(second.id, first.id);
        let all = service.for_task(&task_id).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].rating, FeedbackRating::Up);

        // Motivo largo de más se rechaza; vacío equivale a ausente.
        assert_eq!(
            service
                .save(NewFeedback {
                    task_id: task_id.clone(),
                    attempt_id: attempt_id.clone(),
                    rating: FeedbackRating::Up,
                    reason: Some("x".repeat(1001)),
                })
                .await
                .unwrap_err(),
            FeedbackIpcError::InvalidInput
        );
    }

    #[tokio::test]
    async fn a_temporary_sqlite_base_rejects_unknown_or_mismatched_attempts() {
        let directory =
            std::env::temp_dir().join(format!("boetos-feedback-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let repository = Arc::new(
            boetos_tasks::SqliteRepository::open(directory.join("tasks.sqlite3"))
                .await
                .unwrap(),
        );
        let (_, task_id, attempt_id) = finished_attempt(&repository, None).await;
        let service = FeedbackService {
            repository: Arc::clone(&repository) as Arc<dyn FeedbackRepository>,
        };
        assert_eq!(
            service
                .save(NewFeedback {
                    task_id,
                    attempt_id: "otro-intento".into(),
                    rating: FeedbackRating::Up,
                    reason: None,
                })
                .await
                .unwrap_err(),
            FeedbackIpcError::NotFound
        );
        assert_eq!(
            service
                .save(NewFeedback {
                    task_id: "otra-tarea".into(),
                    attempt_id,
                    rating: FeedbackRating::Up,
                    reason: None,
                })
                .await
                .unwrap_err(),
            FeedbackIpcError::NotFound
        );
        drop(service);
        drop(repository);
        // La base puede seguir abierta un instante en Windows; la limpieza es best-effort.
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn ratings_of_several_attempts_are_listed_oldest_first() {
        let repository = Arc::new(MemoryRepository::default());
        let (tasks, task_id, attempt_id) = finished_attempt(&repository, Some("review:test")).await;
        let service = FeedbackService {
            repository: Arc::clone(&repository) as Arc<dyn FeedbackRepository>,
        };
        service
            .save(NewFeedback {
                task_id: task_id.clone(),
                attempt_id: attempt_id.clone(),
                rating: FeedbackRating::Up,
                reason: None,
            })
            .await
            .unwrap();
        // Segundo intento de la misma tarea (reintento con la clave de creación).
        let retried = tasks
            .retry_task(
                task_id.clone(),
                StartTaskInput {
                    retry_key: Some("review:test".into()),
                    ..StartTaskInput::new("Resumir")
                },
            )
            .await
            .unwrap();
        service
            .save(NewFeedback {
                task_id: task_id.clone(),
                attempt_id: retried.attempt_id,
                rating: FeedbackRating::Down,
                reason: Some("mejor el primero".into()),
            })
            .await
            .unwrap();
        let all = service.for_task(&task_id).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].attempt_id, attempt_id);
        assert_eq!(all[0].rating, FeedbackRating::Up);
        assert_eq!(all[1].rating, FeedbackRating::Down);
    }
}

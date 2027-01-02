use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use boetos_tasks::{
    ActivityEvent, ActivitySnapshot, Attempt, AttemptState, EventType, PreferencesPatch,
    PreferencesRepository, RepositoryError, SqliteRepository, Stage, StartTaskInput, StartedTask,
    StreamChunk, Task, TaskHistoryCursor, TaskService, TaskStore, TimeLimits,
};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State, ipc::Channel};
use tokio::{sync::broadcast, time};

use crate::{
    contract::{
        DemoActivity, DemoStage, DemoState, PANEL_LABEL, TASK_ACTIVITY_EVENT, TASK_ACTIVITY_RESYNC,
        TaskIpcError,
    },
    conversation_ipc, data_dir,
    review_executor::ReviewExecutor,
    shell,
};

pub(crate) const MAX_OBJECTIVE_BYTES: usize = 8 * 1024;
const MAX_REQUEST_ID_BYTES: usize = 128;
const STREAM_WINDOW: Duration = Duration::from_millis(32);

pub struct DesktopTasks {
    service: TaskService,
    /// Mismo registro que usa el servicio como ejecutor: valida los planes al iniciar.
    reviews: Arc<ReviewExecutor>,
    /// Preferencias del usuario (secciones `language`, `provider`, `shell`, `retention`);
    /// el mismo repositorio SQLite que la base de tareas.
    preferences: Arc<dyn PreferencesRepository>,
    stream: Mutex<Option<Channel<StreamChunk>>>,
}

impl From<RepositoryError> for TaskIpcError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::RequestConflict => Self::RequestConflict,
            RepositoryError::Busy => Self::Busy,
            RepositoryError::ShuttingDown => Self::ShuttingDown,
            RepositoryError::NotFound => Self::NotFound,
            RepositoryError::InvalidInput => Self::InvalidInput,
            RepositoryError::RetryInputMismatch => Self::RetryInputMismatch,
            RepositoryError::Storage(_) => Self::Storage,
        }
    }
}

impl DesktopTasks {
    pub(crate) fn new(
        service: TaskService,
        reviews: Arc<ReviewExecutor>,
        preferences: Arc<dyn PreferencesRepository>,
    ) -> Self {
        Self {
            service,
            reviews,
            preferences,
            stream: Mutex::new(None),
        }
    }

    /// Preferencias compartidas con el host (tamaño del avatar, ajustes, retención).
    pub(crate) fn preferences(&self) -> Arc<dyn PreferencesRepository> {
        Arc::clone(&self.preferences)
    }

    pub(crate) fn service(&self) -> &TaskService {
        &self.service
    }

    /// Abre la base SQLite y devuelve el repositorio, que el host comparte con
    /// las preferencias y las conversaciones.
    pub fn setup(
        app: &AppHandle,
        reviews: Arc<ReviewExecutor>,
    ) -> Result<Arc<SqliteRepository>, Box<dyn std::error::Error>> {
        let directory = data_dir::resolve(app)?;
        std::fs::create_dir_all(&directory)?;
        let executor = Arc::clone(&reviews);
        let path = directory.join("tasks.sqlite3");
        let new_profile = !path.exists();
        let (repository, service, snapshot) = tauri::async_runtime::block_on(async {
            let repository = Arc::new(SqliteRepository::open(path).await?);
            if new_profile {
                // Solo la primera vez: después manda lo que la persona elija.
                repository
                    .update(&PreferencesPatch {
                        language: Some(crate::host_text::system_language().to_owned()),
                        ..PreferencesPatch::default()
                    })
                    .await?;
            }
            let service = TaskService::new(
                Arc::clone(&repository) as Arc<dyn TaskStore>,
                executor,
                TimeLimits::default(),
            );
            service.recover().await?;
            let snapshot = service.get_activity().await?;
            Ok::<_, RepositoryError>((repository, service, snapshot))
        })?;
        let events = service.subscribe_activity();
        let stream = service.subscribe_stream();
        app.manage(Self::new(
            service,
            reviews,
            Arc::clone(&repository) as Arc<dyn PreferencesRepository>,
        ));
        shell::set_task_projection(app, snapshot_projection(&snapshot))?;
        tauri::async_runtime::spawn(forward_events(app.clone(), events));
        tauri::async_runtime::spawn(forward_stream(app.clone(), stream));
        Ok(repository)
    }

    /// Un `payload` nulo corre el simulador; si no, debe ser exactamente el de un
    /// plan registrado y vigente. Cualquier otro caso se rechaza antes de crear la tarea.
    fn validate_input(&self, input: &StartTaskInput) -> Result<(), TaskIpcError> {
        if input.objective.trim().is_empty() || input.objective.len() > MAX_OBJECTIVE_BYTES {
            return Err(TaskIpcError::InvalidInput);
        }
        match &input.payload {
            Value::Null => Ok(()),
            payload => payload
                .get("review_plan_id")
                .and_then(Value::as_str)
                .filter(|id| *payload == ReviewExecutor::payload(id) && self.reviews.contains(id))
                .map(|_| ())
                .ok_or(TaskIpcError::InvalidInput),
        }
    }

    pub(crate) async fn start(
        &self,
        request_id: String,
        input: StartTaskInput,
    ) -> Result<StartedTask, TaskIpcError> {
        self.validate_input(&input)?;
        if request_id.trim().is_empty() || request_id.len() > MAX_REQUEST_ID_BYTES {
            return Err(TaskIpcError::InvalidInput);
        }
        Ok(self.service.start_task(request_id, input).await?)
    }

    pub(crate) async fn retry(
        &self,
        task_id: String,
        input: StartTaskInput,
    ) -> Result<StartedTask, TaskIpcError> {
        self.validate_input(&input)?;
        Ok(self.service.retry_task(task_id, input).await?)
    }

    pub async fn cancel_active(&self) -> Result<(), RepositoryError> {
        let snapshot = self.service.get_activity().await?;
        if let Some(task) = snapshot.tasks.iter().find(|task| {
            task.attempts
                .last()
                .is_some_and(|attempt| !attempt.state.is_terminal())
        }) {
            self.service.cancel_task(&task.id).await?;
        }
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<(), RepositoryError> {
        self.service.shutdown().await
    }
}

fn project(state: AttemptState, stage: Option<Stage>) -> DemoActivity {
    let state = match state {
        AttemptState::Queued => DemoState::Queued,
        AttemptState::Running => DemoState::Running,
        AttemptState::Cancelling => DemoState::Cancelling,
        AttemptState::Completed => DemoState::Completed,
        AttemptState::Failed => DemoState::Failed,
        AttemptState::Cancelled => DemoState::Cancelled,
        AttemptState::Interrupted => DemoState::Interrupted,
    };
    let stage = stage.map(|stage| match stage {
        Stage::PreparingInput => DemoStage::PreparingInput,
        Stage::Sending => DemoStage::Sending,
        Stage::Streaming => DemoStage::Streaming,
        Stage::Verifying => DemoStage::Verifying,
        Stage::Repairing => DemoStage::Repairing,
        Stage::Planning => DemoStage::Planning,
        Stage::Delegating => DemoStage::Delegating,
        Stage::Consolidating => DemoStage::Consolidating,
    });
    DemoActivity {
        state,
        stage,
        warnings: None,
    }
}

fn snapshot_projection(snapshot: &ActivitySnapshot) -> Option<DemoActivity> {
    snapshot
        .tasks
        .iter()
        .filter_map(|task| task.attempts.last())
        .max_by_key(|attempt: &&Attempt| (!attempt.state.is_terminal(), &attempt.created_at))
        .map(|attempt| project(attempt.state, attempt.stage))
}

async fn forward_events(app: AppHandle, mut events: broadcast::Receiver<ActivityEvent>) {
    let mut cursor = 0;
    loop {
        match events.recv().await {
            Ok(event) if event.seq > cursor => {
                cursor = event.seq;
                if event.event_type == EventType::TaskDeleted {
                    shell::report(refresh_projection(&app).await.map(|_| ()));
                } else {
                    publish_projection(&app, Some(project(event.state, event.stage)));
                }
                let ended = (event.event_type == EventType::StateChanged
                    && event.state.is_terminal())
                .then(|| (event.task_id.clone(), event.attempt_id.clone()));
                shell::report(app.emit_to(PANEL_LABEL, TASK_ACTIVITY_EVENT, event));
                if let Some((task_id, attempt_id)) = ended {
                    conversation_ipc::announce_terminal(&app, &task_id, &attempt_id).await;
                }
            }
            Ok(_) => (),
            Err(broadcast::error::RecvError::Lagged(_)) => {
                shell::report(app.emit_to(PANEL_LABEL, TASK_ACTIVITY_RESYNC, ()));
                match refresh_projection(&app).await {
                    Ok(new_cursor) => cursor = new_cursor,
                    Err(error) => {
                        log_warn!("no se pudo resincronizar la actividad: {error}")
                    }
                }
                // Un salto de secuencia pudo esconder un cierre de tarea: completar conversaciones.
                conversation_ipc::catch_up(&app).await;
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

async fn refresh_projection(app: &AppHandle) -> Result<i64, RepositoryError> {
    let snapshot = app.state::<DesktopTasks>().service.get_activity().await?;
    publish_projection(app, snapshot_projection(&snapshot));
    Ok(snapshot.cursor)
}

fn publish_projection(app: &AppHandle, projection: Option<DemoActivity>) {
    let target = app.clone();
    shell::report(app.run_on_main_thread(move || {
        shell::report(shell::set_task_projection(&target, projection))
    }));
}

async fn forward_stream(app: AppHandle, mut source: broadcast::Receiver<StreamChunk>) {
    use broadcast::error::RecvError;
    loop {
        let mut chunk = match source.recv().await {
            Ok(chunk) => chunk,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let deadline = time::Instant::now() + STREAM_WINDOW;
        loop {
            match time::timeout_at(deadline, source.recv()).await {
                Ok(Ok(next)) if next.attempt_id == chunk.attempt_id => {
                    chunk.text.push_str(&next.text)
                }
                Ok(Ok(next)) => {
                    send_chunk(&app, chunk);
                    chunk = next;
                }
                Ok(Err(RecvError::Lagged(_))) => break,
                Ok(Err(RecvError::Closed)) => {
                    send_chunk(&app, chunk);
                    return;
                }
                Err(_) => break,
            }
        }
        send_chunk(&app, chunk);
    }
}

fn send_chunk(app: &AppHandle, chunk: StreamChunk) {
    let tasks = app.state::<DesktopTasks>();
    if let Ok(mut stream) = tasks.stream.lock()
        && stream
            .as_ref()
            .is_some_and(|channel| channel.send(chunk).is_err())
    {
        *stream = None;
    }
}

#[tauri::command]
pub async fn start_task(
    tasks: State<'_, DesktopTasks>,
    request_id: String,
    input: StartTaskInput,
) -> Result<StartedTask, TaskIpcError> {
    tasks.start(request_id, input).await
}

#[tauri::command]
pub async fn retry_task(
    tasks: State<'_, DesktopTasks>,
    task_id: String,
    input: StartTaskInput,
) -> Result<StartedTask, TaskIpcError> {
    tasks.retry(task_id, input).await
}

#[tauri::command]
pub async fn cancel_task(
    tasks: State<'_, DesktopTasks>,
    task_id: String,
) -> Result<AttemptState, TaskIpcError> {
    Ok(tasks.service.cancel_task(&task_id).await?)
}

#[tauri::command]
pub async fn get_task(
    tasks: State<'_, DesktopTasks>,
    task_id: String,
) -> Result<Option<Task>, TaskIpcError> {
    Ok(tasks.service.get_task(&task_id).await?)
}

#[tauri::command]
/// Reads recent and active tasks, or a page strictly older than `before`.
/// Storage errors use the same error codes as `get_task`.
pub async fn get_activity(
    tasks: State<'_, DesktopTasks>,
    before: Option<TaskHistoryCursor>,
) -> Result<ActivitySnapshot, TaskIpcError> {
    Ok(match before {
        Some(before) => tasks.service.history_before(before).await?,
        None => tasks.service.get_activity().await?,
    })
}

#[tauri::command]
pub fn subscribe_stream(
    tasks: State<'_, DesktopTasks>,
    stream: Channel<StreamChunk>,
) -> Result<u32, TaskIpcError> {
    let id = stream.id();
    *tasks.stream.lock().map_err(|_| TaskIpcError::Storage)? = Some(stream);
    Ok(id)
}

#[tauri::command]
pub fn unsubscribe_stream(
    tasks: State<'_, DesktopTasks>,
    subscription_id: u32,
) -> Result<(), TaskIpcError> {
    let mut stream = tasks.stream.lock().map_err(|_| TaskIpcError::Storage)?;
    if stream
        .as_ref()
        .is_some_and(|channel| channel.id() == subscription_id)
    {
        *stream = None;
    }
    Ok(())
}

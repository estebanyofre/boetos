//! Conversaciones y mensajes (solo panel).
//!
//! El panel crea conversaciones, agrega mensajes de usuario y adhiere tareas. El
//! host es dueño del ciclo de vida: cuando una tarea adherida llega a un estado
//! terminal agrega él mismo el mensaje del asistente (resultado o error
//! clasificado) y avisa al panel con `conversation_message`.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use boetos_tasks::{
    ApprovalLevel, Conversation, ConversationMatch, Message, MessageRole, MessageStatus,
};
use boetos_tasks::{
    AttemptState, ConversationRepository, DeleteTasks, RepositoryError, SqliteRepository,
    TaskService,
};
use boetos_tasks::{ChatImages, ImageError, ImageRef, MAX_IMAGE_BYTES, MAX_IMAGES, with_images};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{
    contract::{CONVERSATION_MESSAGE_EVENT, ConversationIpcError, PANEL_LABEL},
    shell,
    task_ipc::DesktopTasks,
};

const MAX_CONTENT_BYTES: usize = 64 * 1024;

impl From<RepositoryError> for ConversationIpcError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::InvalidInput => Self::InvalidInput,
            RepositoryError::NotFound => Self::NotFound,
            RepositoryError::Busy => Self::Busy,
            _ => Self::Storage,
        }
    }
}

#[derive(Default)]
struct Links {
    /// Tarea → conversación. Se reconstruye al arrancar y crece con `attach_task`.
    attached: HashMap<String, String>,
    /// Intentos ya anunciados: cada intento terminal produce un solo mensaje.
    announced: HashSet<String>,
}

pub struct ConversationService {
    repository: Arc<dyn ConversationRepository>,
    tasks: TaskService,
    links: Mutex<Links>,
}

pub fn setup(
    app: &AppHandle,
    repository: Arc<SqliteRepository>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tasks = app.state::<DesktopTasks>().service().clone();
    let service = ConversationService::new(repository.clone(), tasks);
    tauri::async_runtime::block_on(async {
        service
            .rebuild_links()
            .await
            .map_err(|error| error.to_string())?;
        // Al arrancar, completa los mensajes que falten de intentos ya terminados.
        service
            .catch_up()
            .await
            .map_err(|_| "no se pudo completar la conversación al arrancar".to_owned())
    })?;
    app.manage(service);
    app.manage(repository);
    Ok(())
}

/// Revisa las tareas adheridas terminadas y agrega el mensaje que falte. Se usa
/// al arrancar y cuando el panel pide una resincronización de la actividad.
pub async fn catch_up(app: &AppHandle) {
    if let Some(service) = app.try_state::<ConversationService>()
        && let Err(error) = service.catch_up().await
    {
        log_warn!("no se pudo completar la conversación al resincronizar: {error:?}");
    }
}

/// Anuncia el cierre de un intento en su conversación, si la hay.
pub async fn announce_terminal(app: &AppHandle, task_id: &str, attempt_id: &str) {
    let Some(service) = app.try_state::<ConversationService>() else {
        return;
    };
    match service.announce(task_id, attempt_id).await {
        Ok(Some(message)) => {
            shell::report(app.emit_to(PANEL_LABEL, CONVERSATION_MESSAGE_EVENT, message))
        }
        Ok(None) => (),
        Err(error) => {
            log_warn!("no se pudo registrar el resultado en la conversación: {error:?}")
        }
    }
}

impl ConversationService {
    pub(crate) fn new(repository: Arc<dyn ConversationRepository>, tasks: TaskService) -> Self {
        Self {
            repository,
            tasks,
            links: Mutex::new(Links::default()),
        }
    }

    fn links(&self) -> MutexGuard<'_, Links> {
        self.links.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn rebuild_links(&self) -> Result<(), RepositoryError> {
        let mut attached = HashMap::new();
        for conversation in self.repository.list_conversations().await? {
            for task_id in self
                .repository
                .conversation_task_ids(&conversation.id)
                .await?
            {
                attached.insert(task_id, conversation.id.clone());
            }
        }
        self.links().attached = attached;
        Ok(())
    }

    pub(crate) async fn list(&self) -> Result<Vec<Conversation>, ConversationIpcError> {
        Ok(self.repository.list_conversations().await?)
    }

    pub(crate) async fn messages(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<Message>, ConversationIpcError> {
        Ok(self.repository.messages(conversation_id).await?)
    }

    /// Fija o desfija una conversación; NotFound si no existe.
    pub(crate) async fn set_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> Result<Conversation, ConversationIpcError> {
        Ok(self
            .repository
            .set_conversation_pinned(conversation_id, pinned)
            .await?)
    }

    /// Cambia el nivel de aprobación de un chat; NotFound si no existe.
    pub(crate) async fn set_approval(
        &self,
        conversation_id: &str,
        level: ApprovalLevel,
    ) -> Result<Conversation, ConversationIpcError> {
        Ok(self
            .repository
            .set_conversation_approval(conversation_id, level)
            .await?)
    }

    /// Vincula un chat a un proyecto o lo desvincula; NotFound si alguno no existe.
    pub(crate) async fn set_project(
        &self,
        conversation_id: &str,
        project_id: Option<String>,
    ) -> Result<Conversation, ConversationIpcError> {
        Ok(self
            .repository
            .set_conversation_project(conversation_id, project_id)
            .await?)
    }

    pub(crate) async fn create(&self, title: &str) -> Result<Conversation, ConversationIpcError> {
        Ok(self.repository.create_conversation(title).await?)
    }

    /// Solo mensajes de usuario: los del asistente los escribe el host.
    pub(crate) async fn append(
        &self,
        conversation_id: &str,
        content: &str,
    ) -> Result<Message, ConversationIpcError> {
        if content.trim().is_empty() || content.len() > MAX_CONTENT_BYTES {
            return Err(ConversationIpcError::InvalidInput);
        }
        Ok(self
            .repository
            .append_message(conversation_id, MessageRole::User, content)
            .await?)
    }

    /// Como [`append`](Self::append), con imágenes en base64. El texto puede ir vacío. Se
    /// guardan sin metadatos, todas o ninguna.
    pub(crate) async fn append_with_images(
        &self,
        store: Arc<ChatImages>,
        conversation_id: &str,
        content: &str,
        images: Vec<String>,
    ) -> Result<Message, ConversationIpcError> {
        let invalid = ConversationIpcError::InvalidInput;
        if content.len() > MAX_CONTENT_BYTES
            || images.len() > MAX_IMAGES
            || images.iter().any(|data| data.len() > MAX_IMAGE_BYTES * 2)
        {
            return Err(invalid);
        }
        let decoded = images
            .iter()
            .map(|data| STANDARD.decode(data))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ConversationIpcError::InvalidInput)?;
        let (chat, folder) = (conversation_id.to_owned(), Arc::clone(&store));
        let saved = tokio::task::spawn_blocking(move || folder.save(&chat, &decoded))
            .await
            .map_err(|_| ConversationIpcError::Storage)?
            .map_err(|error| match error {
                ImageError::Storage => ConversationIpcError::Storage,
                _ => ConversationIpcError::InvalidInput,
            })?;
        let text = with_images(content, saved.clone());
        let appended = self
            .repository
            .append_message(conversation_id, MessageRole::User, &text)
            .await;
        if appended.is_err() {
            store.discard(conversation_id, &saved);
        }
        Ok(appended?)
    }

    /// Con `delete_tasks`, borra también las tareas de la conversación (`Busy` si
    /// alguna sigue activa); si no, las conserva sin vínculo.
    pub(crate) async fn delete(
        &self,
        conversation_id: &str,
        delete_tasks: bool,
    ) -> Result<(), ConversationIpcError> {
        let mode = if delete_tasks {
            DeleteTasks::Include
        } else {
            DeleteTasks::Detach
        };
        let deletion = self
            .repository
            .delete_conversation(conversation_id, mode)
            .await?;
        self.tasks.publish_events(deletion.tasks_removed);
        self.links()
            .attached
            .retain(|_, conversation| conversation != conversation_id);
        Ok(())
    }

    /// Vincula la tarea y, si ya terminó antes de vincularse, devuelve su mensaje.
    pub(crate) async fn attach(
        &self,
        conversation_id: &str,
        task_id: &str,
    ) -> Result<Option<Message>, ConversationIpcError> {
        let task = self
            .tasks
            .get_task(task_id)
            .await?
            .ok_or(ConversationIpcError::NotFound)?;
        self.repository
            .attach_task(conversation_id, task_id)
            .await?;
        let already_attached = self
            .links()
            .attached
            .insert(task_id.to_owned(), conversation_id.to_owned())
            .is_some();
        match task.attempts.last() {
            Some(attempt) if !already_attached && attempt.state.is_terminal() => {
                self.announce_attempt(conversation_id, attempt.clone())
                    .await
            }
            _ => Ok(None),
        }
    }

    /// Agrega el mensaje del asistente de un intento terminal, una sola vez.
    pub(crate) async fn announce(
        &self,
        task_id: &str,
        attempt_id: &str,
    ) -> Result<Option<Message>, ConversationIpcError> {
        let conversation_id = match self.links().attached.get(task_id) {
            Some(conversation_id) => conversation_id.clone(),
            None => return Ok(None),
        };
        let attempt = match self.tasks.get_task(task_id).await {
            Ok(Some(task)) => task
                .attempts
                .iter()
                .find(|attempt| attempt.id == attempt_id)
                .cloned(),
            Ok(None) | Err(_) => return Ok(None),
        };
        match attempt {
            Some(attempt) => self.announce_attempt(&conversation_id, attempt).await,
            None => Ok(None),
        }
    }

    /// Recorre las tareas adheridas y completa los mensajes de intentos
    /// terminados que falten (arranque o resincronización), sin repetir ninguno.
    pub(crate) async fn catch_up(&self) -> Result<(), ConversationIpcError> {
        let pairs: Vec<(String, String)> = {
            self.links()
                .attached
                .iter()
                .map(|(task_id, conversation_id)| (task_id.clone(), conversation_id.clone()))
                .collect()
        };
        for (task_id, conversation_id) in pairs {
            let task = match self.tasks.get_task(&task_id).await {
                Ok(Some(task)) => task,
                Ok(None) | Err(_) => continue,
            };
            for attempt in task.attempts.iter().filter(|a| a.state.is_terminal()) {
                self.announce_attempt(&conversation_id, attempt.clone())
                    .await?;
            }
        }
        Ok(())
    }

    /// Cuerpo común de `announce` y `catch_up`: un intento terminal produce un
    /// solo mensaje. Un intento ya anunciado en esta sesión se salta; uno de una
    /// sesión anterior se reconoce porque la conversación ya tiene ese texto.
    async fn announce_attempt(
        &self,
        conversation_id: &str,
        attempt: boetos_tasks::Attempt,
    ) -> Result<Option<Message>, ConversationIpcError> {
        let Some(content) = attempt_text(&attempt) else {
            return Ok(None);
        };
        if !self.links().announced.insert(attempt.id.clone()) {
            return Ok(None);
        }
        let already = self
            .repository
            .messages(conversation_id)
            .await?
            .iter()
            .any(|message| {
                message.role == MessageRole::Assistant
                    && message.status == MessageStatus::Complete
                    && message.content == content
            });
        if already {
            return Ok(None);
        }
        match self
            .repository
            .append_message(conversation_id, MessageRole::Assistant, &content)
            .await
        {
            Ok(message) => Ok(Some(message)),
            Err(error) => {
                self.links().announced.remove(&attempt.id);
                Err(error.into())
            }
        }
    }
}

/// Texto del asistente para un intento terminal; `None` si no hay nada que decir.
fn attempt_text(attempt: &boetos_tasks::Attempt) -> Option<String> {
    match attempt.state {
        AttemptState::Completed => attempt
            .result
            .as_ref()
            .map(|result| boetos_tasks::neutralize_reserved_fences(&result.summary)),
        AttemptState::Failed => {
            let code = attempt
                .error_code
                .and_then(|code| serde_json::to_value(code).ok())
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| "unknown".to_owned());
            Some(format!("No se pudo completar la tarea: {code}."))
        }
        AttemptState::Cancelled => Some("La tarea se canceló.".to_owned()),
        AttemptState::Interrupted => Some("La tarea se interrumpió.".to_owned()),
        AttemptState::Queued | AttemptState::Running | AttemptState::Cancelling => None,
    }
}

#[tauri::command]
pub async fn list_conversations(
    service: State<'_, ConversationService>,
) -> Result<Vec<Conversation>, ConversationIpcError> {
    service.list().await
}

/// Renombra el chat sin cambiar sus mensajes ni su orden. El repositorio valida el título.
#[tauri::command]
pub async fn rename_conversation(
    service: State<'_, ConversationService>,
    conversation_id: String,
    title: String,
) -> Result<Conversation, ConversationIpcError> {
    Ok(service
        .repository
        .rename_conversation(&conversation_id, &title)
        .await?)
}

/// Busca texto literal en los títulos y mensajes. `offset` omite resultados y `limit` acota
/// la página (máximo 101). Devuelve punteros, sin copiar el contenido de los mensajes.
#[tauri::command]
pub async fn search_conversations(
    repository: State<'_, Arc<SqliteRepository>>,
    query: String,
    offset: u32,
    limit: u32,
) -> Result<Vec<ConversationMatch>, ConversationIpcError> {
    Ok(repository
        .search_conversations(&query, offset, limit)
        .await?)
}

/// Guarda el Markdown ya preparado por el panel en la ruta elegida en el diálogo nativo.
/// `dialog_title` es el rótulo localizado. Cancelar devuelve `false`; si falla el diálogo
/// o la escritura, devuelve `storage`. No acepta rutas desde la UI.
#[tauri::command]
pub async fn save_conversation_markdown(
    app: AppHandle,
    window: WebviewWindow,
    markdown: String,
    dialog_title: String,
) -> Result<bool, ConversationIpcError> {
    if window.label() != PANEL_LABEL || dialog_title.chars().count() > 120 {
        return Err(ConversationIpcError::InvalidInput);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(dialog_title)
            .set_file_name("Boetos.md")
            .add_filter("Markdown", &["md"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = path
            .into_path()
            .map_err(|_| ConversationIpcError::Storage)?;
        write_markdown(&path, &markdown).map_err(|_| ConversationIpcError::Storage)?;
        Ok(true)
    })
    .await
    .map_err(|_| ConversationIpcError::Storage)?
}

/// Escribe junto al destino y lo reemplaza solo cuando el Markdown quedó entero en el disco.
/// Propaga errores de E/S y conserva el archivo anterior si falla la escritura.
fn write_markdown(path: &Path, markdown: &str) -> io::Result<()> {
    let temporary = path.with_file_name(format!(".boetos-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let written = file
        .write_all(markdown.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let replaced = written.and_then(|()| fs::rename(&temporary, path));
    if replaced.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    replaced
}

#[tauri::command]
pub async fn get_messages(
    service: State<'_, ConversationService>,
    conversation_id: String,
) -> Result<Vec<Message>, ConversationIpcError> {
    service.messages(&conversation_id).await
}

#[tauri::command]
pub async fn create_conversation(
    service: State<'_, ConversationService>,
    title: String,
) -> Result<Conversation, ConversationIpcError> {
    service.create(&title).await
}

/// Fija (pinned = true) o desfija una conversación para ordenar el listado.
#[tauri::command]
pub async fn set_conversation_pinned(
    service: State<'_, ConversationService>,
    conversation_id: String,
    pinned: bool,
) -> Result<Conversation, ConversationIpcError> {
    service.set_pinned(&conversation_id, pinned).await
}

/// Cambia cuándo pide permiso el agente en un chat; rige desde su próxima acción.
#[tauri::command]
pub async fn set_conversation_approval(
    service: State<'_, ConversationService>,
    conversation_id: String,
    level: ApprovalLevel,
) -> Result<Conversation, ConversationIpcError> {
    service.set_approval(&conversation_id, level).await
}

/// Vincula el chat a un proyecto (o lo quita con `null`): el agente trabaja en su carpeta.
#[tauri::command]
pub async fn set_conversation_project(
    service: State<'_, ConversationService>,
    conversation_id: String,
    project_id: Option<String>,
) -> Result<Conversation, ConversationIpcError> {
    service.set_project(&conversation_id, project_id).await
}

#[tauri::command]
pub async fn append_message(
    service: State<'_, ConversationService>,
    orchestrator: State<'_, crate::orchestrator::Orchestrator>,
    conversation_id: String,
    content: String,
    images: Option<Vec<String>>,
) -> Result<Message, ConversationIpcError> {
    match images {
        Some(images) if !images.is_empty() => {
            let store = orchestrator
                .chat_images()
                .ok_or(ConversationIpcError::Storage)?;
            service
                .append_with_images(store, &conversation_id, &content, images)
                .await
        }
        _ => service.append(&conversation_id, &content).await,
    }
}

/// Una imagen de un mensaje como URL `data:`; `None` si ya no está.
#[tauri::command]
pub async fn get_chat_image(
    orchestrator: State<'_, crate::orchestrator::Orchestrator>,
    conversation_id: String,
    id: String,
    mime: String,
) -> Result<Option<String>, ConversationIpcError> {
    let Some(store) = orchestrator.chat_images() else {
        return Ok(None);
    };
    let image = ImageRef { id, mime };
    tokio::task::spawn_blocking(move || {
        store
            .load(&conversation_id, &image)
            .map(|bytes| format!("data:{};base64,{}", image.mime, STANDARD.encode(bytes)))
    })
    .await
    .map_err(|_| ConversationIpcError::Storage)
}

#[tauri::command]
pub async fn delete_conversation(
    service: State<'_, ConversationService>,
    orchestrator: State<'_, crate::orchestrator::Orchestrator>,
    conversation_id: String,
    delete_tasks: bool,
) -> Result<(), ConversationIpcError> {
    service.delete(&conversation_id, delete_tasks).await?;
    if let Some(images) = orchestrator.chat_images() {
        let chat = conversation_id.clone();
        shell::report(tokio::task::spawn_blocking(move || images.forget(&chat)).await);
    }
    // Las copias guardan contenido del proyecto: se van con el chat.
    if let Some(copies) = orchestrator.file_copies() {
        shell::report(tokio::task::spawn_blocking(move || copies.forget(&conversation_id)).await);
    }
    Ok(())
}

#[tauri::command]
pub async fn attach_task(
    app: AppHandle,
    service: State<'_, ConversationService>,
    conversation_id: String,
    task_id: String,
) -> Result<(), ConversationIpcError> {
    if let Some(message) = service.attach(&conversation_id, &task_id).await? {
        shell::report(app.emit_to(PANEL_LABEL, CONVERSATION_MESSAGE_EVENT, message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use boetos_tasks::{
        ControlledExecutor, ErrorCode, ExecutionOutcome, MemoryRepository, StartTaskInput,
        TimeLimits,
    };

    use super::*;

    fn service_with(
        executor: Arc<dyn boetos_tasks::TaskExecutor>,
    ) -> (ConversationService, TaskService) {
        let repository = Arc::new(MemoryRepository::default());
        let tasks = TaskService::new(
            Arc::clone(&repository) as Arc<dyn boetos_tasks::TaskStore>,
            executor,
            TimeLimits::default(),
        );
        (ConversationService::new(repository, tasks.clone()), tasks)
    }

    async fn finished(tasks: &TaskService, task_id: &str) {
        for _ in 0..500 {
            let task = tasks.get_task(task_id).await.unwrap().unwrap();
            if task.attempts.last().unwrap().state.is_terminal() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("la tarea no terminó");
    }

    #[tokio::test]
    async fn conversations_hold_user_messages_in_order_and_validate_input() {
        let (service, _) = service_with(Arc::new(boetos_tasks::SimulatedExecutor));
        let conversation = service.create("  Revisión  ").await.unwrap();
        assert_eq!(conversation.title, "Revisión");
        assert_eq!(
            service.create("   ").await.unwrap_err(),
            ConversationIpcError::InvalidInput
        );
        service.append(&conversation.id, "uno").await.unwrap();
        let second = service.append(&conversation.id, "dos").await.unwrap();
        assert_eq!((second.ordinal, second.role), (2, MessageRole::User));
        for content in ["", "  \n", &"x".repeat(MAX_CONTENT_BYTES + 1)] {
            assert_eq!(
                service.append(&conversation.id, content).await.unwrap_err(),
                ConversationIpcError::InvalidInput
            );
        }
        assert_eq!(
            service.append("desconocida", "hola").await.unwrap_err(),
            ConversationIpcError::NotFound
        );
        let texts: Vec<_> = service
            .messages(&conversation.id)
            .await
            .unwrap()
            .into_iter()
            .map(|message| message.content)
            .collect();
        assert_eq!(texts, ["uno", "dos"]);
        assert_eq!(service.list().await.unwrap().len(), 1);
        service.delete(&conversation.id, false).await.unwrap();
        assert!(service.list().await.unwrap().is_empty());
        assert_eq!(
            service.messages(&conversation.id).await.unwrap_err(),
            ConversationIpcError::NotFound
        );
    }

    #[tokio::test]
    async fn a_terminal_task_adds_one_assistant_message_with_its_result() {
        let (service, tasks) = service_with(Arc::new(boetos_tasks::SimulatedExecutor));
        let conversation = service.create("Demo").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        // Adherida antes de terminar: el anuncio llega con el evento terminal.
        assert_eq!(
            service
                .attach(&conversation.id, &started.task_id)
                .await
                .unwrap(),
            None
        );
        finished(&tasks, &started.task_id).await;
        let message = service
            .announce(&started.task_id, &started.attempt_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.role, MessageRole::Assistant);
        let task = tasks.get_task(&started.task_id).await.unwrap().unwrap();
        let summary = &task.attempts[0].result.as_ref().unwrap().summary;
        assert_eq!(&message.content, summary);
        // Un intento se anuncia una sola vez, y las tareas ajenas no dejan rastro.
        assert_eq!(
            service
                .announce(&started.task_id, &started.attempt_id)
                .await
                .unwrap(),
            None
        );
        assert_eq!(service.announce("otra", "otro").await.unwrap(), None);
        assert_eq!(service.messages(&conversation.id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn attaching_an_already_finished_task_announces_it_once() {
        let (service, tasks) = service_with(Arc::new(boetos_tasks::SimulatedExecutor));
        let conversation = service.create("Demo").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        finished(&tasks, &started.task_id).await;
        let message = service
            .attach(&conversation.id, &started.task_id)
            .await
            .unwrap();
        assert_eq!(message.unwrap().role, MessageRole::Assistant);
        // Repetir el vínculo es idempotente y no duplica el mensaje.
        assert_eq!(
            service
                .attach(&conversation.id, &started.task_id)
                .await
                .unwrap(),
            None
        );
        assert_eq!(service.messages(&conversation.id).await.unwrap().len(), 1);
        assert_eq!(
            service
                .attach(&conversation.id, "no-existe")
                .await
                .unwrap_err(),
            ConversationIpcError::NotFound
        );
        assert_eq!(
            service
                .attach("no-existe", &started.task_id)
                .await
                .unwrap_err(),
            ConversationIpcError::NotFound
        );
    }

    #[tokio::test]
    async fn a_failed_task_reports_its_classified_error() {
        let (executor, mut runs) = ControlledExecutor::new();
        let (service, tasks) = service_with(Arc::new(executor));
        let conversation = service.create("Error").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        service
            .attach(&conversation.id, &started.task_id)
            .await
            .unwrap();
        runs.recv()
            .await
            .unwrap()
            .finish(ExecutionOutcome::Failed(ErrorCode::AuthRequired))
            .unwrap();
        finished(&tasks, &started.task_id).await;
        let message = service
            .announce(&started.task_id, &started.attempt_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            message.content,
            "No se pudo completar la tarea: auth_required."
        );
    }

    #[tokio::test]
    async fn deleting_with_tasks_is_busy_while_one_is_active_and_detaches_otherwise() {
        let (executor, mut runs) = ControlledExecutor::new();
        let (service, tasks) = service_with(Arc::new(executor));
        let conversation = service.create("Activa").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        service
            .attach(&conversation.id, &started.task_id)
            .await
            .unwrap();
        let run = runs.recv().await.unwrap();
        assert_eq!(
            service.delete(&conversation.id, true).await.unwrap_err(),
            ConversationIpcError::Busy
        );
        // Nada se borró.
        assert_eq!(service.list().await.unwrap().len(), 1);
        assert!(tasks.get_task(&started.task_id).await.unwrap().is_some());

        run.finish(ExecutionOutcome::Failed(ErrorCode::ProviderUnavailable))
            .unwrap();
        finished(&tasks, &started.task_id).await;
        let mut events = tasks.subscribe_activity();
        service.delete(&conversation.id, true).await.unwrap();
        assert!(tasks.get_task(&started.task_id).await.unwrap().is_none());
        // Los tombstones llegan a los oyentes en vivo.
        assert_eq!(
            events.recv().await.unwrap().event_type,
            boetos_tasks::EventType::TaskDeleted
        );
    }

    #[tokio::test]
    async fn catch_up_backfills_a_finished_task_exactly_once() {
        let repository = Arc::new(MemoryRepository::default());
        let tasks = TaskService::new(
            Arc::clone(&repository) as Arc<dyn boetos_tasks::TaskStore>,
            Arc::new(boetos_tasks::SimulatedExecutor),
            TimeLimits::default(),
        );
        let conversation = repository.create_conversation("Recuperada").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        for _ in 0..500 {
            let task = tasks.get_task(&started.task_id).await.unwrap().unwrap();
            if task.attempts.last().unwrap().state.is_terminal() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Como tras un reinicio: el vínculo existe en la base, el mensaje no.
        repository
            .attach_task(&conversation.id, &started.task_id)
            .await
            .unwrap();
        let service = ConversationService::new(
            Arc::clone(&repository) as Arc<dyn ConversationRepository>,
            tasks.clone(),
        );
        // El arranque reconstruye el mapa tarea → conversación desde la base.
        service.rebuild_links().await.unwrap();
        service.catch_up().await.unwrap();
        let messages = service.messages(&conversation.id).await.unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, MessageRole::Assistant);
        let task = tasks.get_task(&started.task_id).await.unwrap().unwrap();
        assert_eq!(
            messages[0].content,
            task.attempts[0].result.as_ref().unwrap().summary
        );
        // Repetir el barrido (otra resincronización) no duplica nada, ni tampoco
        // un anuncio en vivo posterior del mismo intento.
        service.catch_up().await.unwrap();
        assert_eq!(
            service
                .announce(&started.task_id, &started.attempt_id)
                .await
                .unwrap(),
            None
        );
        assert_eq!(service.messages(&conversation.id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn detaching_keeps_the_tasks() {
        let (service, tasks) = service_with(Arc::new(boetos_tasks::SimulatedExecutor));
        let conversation = service.create("Demo").await.unwrap();
        let started = tasks
            .start_task("solicitud".into(), StartTaskInput::new("Resumir"))
            .await
            .unwrap();
        service
            .attach(&conversation.id, &started.task_id)
            .await
            .unwrap();
        finished(&tasks, &started.task_id).await;
        service.delete(&conversation.id, false).await.unwrap();
        assert!(tasks.get_task(&started.task_id).await.unwrap().is_some());
        // Ya sin vínculo, un cierre posterior no escribe en ninguna conversación.
        assert_eq!(
            service
                .announce(&started.task_id, &started.attempt_id)
                .await
                .unwrap(),
            None
        );
    }
}

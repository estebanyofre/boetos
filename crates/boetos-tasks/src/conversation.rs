use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{ActivityEvent, ApprovalLevel, RepositoryError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub created_at: String,
    /// Fijada por la persona: el listado la muestra antes que las demás.
    #[serde(default)]
    pub pinned: bool,
    /// Cuándo pide permiso el agente en este chat.
    #[serde(default)]
    pub approval: ApprovalLevel,
    /// Proyecto al que pertenece: el agente trabaja en su carpeta.
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

/// Estado final de una respuesta del chat; los mensajes que no son respuestas son completos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    #[default]
    Complete,
    Stopped,
    Failed,
}

/// Mensaje guardado. `created_at` es UTC o ausente si se guardó antes de registrar su fecha.
/// Las versiones de una respuesta comparten la pregunta original en `reply_to`.
/// `error_code` es la clave localizable del fallo, sin detalle técnico ni datos del proveedor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    /// Starts at 1 and grows by one within a conversation.
    pub ordinal: u32,
    pub role: MessageRole,
    pub content: String,
    pub created_at: Option<String>,
    #[serde(default)]
    pub status: MessageStatus,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub error_code: Option<String>,
}

/// Versión por guardar; un fallo conserva el texto visible y su código localizable.
pub enum AnswerStatus<'a> {
    Complete,
    Stopped,
    Failed(&'a str),
}

/// Efecto confirmado o incierto que pudo dejar una versión de la respuesta.
pub struct ChatEffect {
    pub action: String,
    pub confirmed: bool,
}

/// Pregunta, última versión, efectos de todos sus intentos y contexto anterior para el modelo.
pub struct AnswerContext {
    pub question: Message,
    pub latest: Option<Message>,
    pub history: Vec<Message>,
    pub effects: Vec<ChatEffect>,
}

/// Origen de una coincidencia léxica. Sin mensaje, la coincidencia es por el título.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConversationMatch {
    pub conversation_id: String,
    pub title: String,
    pub message_id: Option<String>,
    pub ordinal: Option<u32>,
}

/// What deleting a conversation does with the tasks it originated (DATA-01).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeleteTasks {
    /// Keep the tasks and unlink them from the conversation.
    #[default]
    Detach,
    /// Also delete their attempts, events, results and feedback. Fails with `Busy` if any of
    /// those tasks is still active; stop it first.
    Include,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationDeletion {
    pub messages_removed: u32,
    /// One tombstone per deleted task, to publish to live clients (see
    /// `TaskService::publish_events`).
    pub tasks_removed: Vec<ActivityEvent>,
}

/// Port for conversations and their ordered messages. Each operation is one transaction.
#[async_trait]
pub trait ConversationRepository: Send + Sync {
    async fn create_conversation(&self, title: &str) -> Result<Conversation, RepositoryError>;
    /// Pinned first, then newest first.
    async fn list_conversations(&self) -> Result<Vec<Conversation>, RepositoryError>;
    /// Guarda el título recortado (1 a 200 caracteres) y devuelve el chat actualizado.
    /// `InvalidInput` si el título no es válido, `NotFound` si no existe el chat.
    async fn rename_conversation(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<Conversation, RepositoryError>;
    /// Pins or unpins a conversation and returns it; NotFound if it does not exist.
    async fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> Result<Conversation, RepositoryError>;
    /// Cambia el nivel de aprobación de un chat; rige desde la próxima acción. `NotFound` si no
    /// existe. Solo por una decisión de la persona.
    async fn set_conversation_approval(
        &self,
        conversation_id: &str,
        level: ApprovalLevel,
    ) -> Result<Conversation, RepositoryError>;
    /// Vincula un chat a un proyecto, o lo desvincula con `None`. `NotFound` si el chat o el
    /// proyecto no existen. Solo por una decisión de la persona.
    async fn set_conversation_project(
        &self,
        conversation_id: &str,
        project_id: Option<String>,
    ) -> Result<Conversation, RepositoryError>;
    /// Messages by ascending ordinal; `NotFound` if the conversation does not exist.
    async fn messages(&self, conversation_id: &str) -> Result<Vec<Message>, RepositoryError>;
    /// Reads at most `limit` latest messages of the chat in ascending ordinal order.
    /// Zero returns an empty list; a nonexistent conversation returns `NotFound`.
    async fn recent_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<Message>, RepositoryError>;
    /// Assigns the next ordinal atomically.
    async fn append_message(
        &self,
        conversation_id: &str,
        role: MessageRole,
        content: &str,
    ) -> Result<Message, RepositoryError>;
    /// Links a task to the conversation that originated it. Idempotent.
    async fn attach_task(
        &self,
        conversation_id: &str,
        task_id: &str,
    ) -> Result<(), RepositoryError>;
    async fn conversation_task_ids(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<String>, RepositoryError>;
    /// Deletes the conversation and its messages in one transaction, per `tasks`.
    async fn delete_conversation(
        &self,
        conversation_id: &str,
        tasks: DeleteTasks,
    ) -> Result<ConversationDeletion, RepositoryError>;
}

pub(crate) fn validate_title(title: &str) -> Result<String, RepositoryError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(RepositoryError::InvalidInput);
    }
    Ok(title.into())
}

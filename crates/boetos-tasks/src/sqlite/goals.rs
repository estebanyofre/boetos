//! El objetivo de un chat: lo que el agente persigue vuelta tras vuelta.

use serde::{Deserialize, Serialize};

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    Active,
    #[default]
    Paused,
    Met,
    /// Sin avance o con un tope alcanzado.
    Stopped,
    Cancelled,
}

impl GoalState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Met => "met",
            Self::Stopped => "stopped",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Lo que la persona fija y lo que ya se consumió.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Goal {
    pub text: String,
    /// Condiciones de cumplimiento, como las escribió la persona.
    pub conditions: String,
    /// Comando que debe terminar bien (solo chats de proyecto); vacío: lo comprueba un modelo.
    pub command: String,
    /// Modelo que comprueba; vacío: el del chat.
    pub checker: String,
    pub max_turns: u32,
    pub max_minutes: u32,
    pub max_tokens: u64,
    pub state: GoalState,
    pub turns: u32,
    pub seconds: u64,
    pub tokens: u64,
    /// Comprobaciones seguidas sin avance.
    pub stale: u32,
    /// Lo que falta o por qué se detuvo.
    pub note: String,
    /// Salida de la última comprobación, para saber si algo cambió.
    pub last_check: String,
}

impl SqliteRepository {
    /// El objetivo del chat, si tiene.
    pub async fn goal(&self, chat: &str) -> Result<Option<Goal>, RepositoryError> {
        let chat = chat.to_owned();
        self.read(move |db| {
            let data: Option<String> = db
                .query_row(
                    "SELECT data FROM chat_goal WHERE conversation_id = ?",
                    [chat],
                    |row| row.get(0),
                )
                .optional()
                .map_err(storage)?;
            Ok(data.and_then(|data| serde_json::from_str(&data).ok()))
        })
        .await
    }

    /// Crea o reemplaza el objetivo del chat. `NotFound` si el chat no existe.
    pub async fn save_goal(&self, chat: &str, goal: &Goal) -> Result<(), RepositoryError> {
        let chat = chat.to_owned();
        let data = serde_json::to_string(goal).map_err(|_| RepositoryError::InvalidInput)?;
        self.write(move |db| {
            require_conversation(db, &chat)?;
            db.execute(
                "INSERT INTO chat_goal (conversation_id, data) VALUES (?1, ?2)
                 ON CONFLICT (conversation_id) DO UPDATE SET data = ?2",
                [&chat, &data],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Al arrancar: lo que quedó en curso queda pausado, no perdido.
    pub async fn pause_goals(&self) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE chat_goal SET data = json_set(data, '$.state', 'paused')
                 WHERE json_extract(data, '$.state') = 'active'",
                [],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }
}

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;

use crate::RepositoryError;

pub const DEFAULT_LANGUAGE: &str = "es";
const MAX_SECTION_BYTES: usize = 64 * 1024;
const MAX_LANGUAGE_CHARS: usize = 35;

/// User preferences. `provider`, `shell` and `retention` are opaque JSON objects owned by the
/// host; this crate only stores them. Missing or malformed stored values fall back to the
/// defaults, so data written by older versions keeps loading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Preferences {
    pub language: String,
    pub provider: Value,
    pub shell: Value,
    /// History deletion and retention rules, host-defined (SEC-01).
    #[serde(default = "empty_object")]
    pub retention: Value,
    /// Conversation provider (kind, base URL, model, credential reference), host-defined.
    #[serde(default = "empty_object")]
    pub chat: Value,
}

fn empty_object() -> Value {
    json!({})
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: DEFAULT_LANGUAGE.into(),
            provider: json!({}),
            shell: json!({}),
            retention: json!({}),
            chat: json!({}),
        }
    }
}

/// Fields left `None` keep their stored value; a section is replaced as a whole.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferencesPatch {
    pub language: Option<String>,
    pub provider: Option<Value>,
    pub shell: Option<Value>,
    pub retention: Option<Value>,
    pub chat: Option<Value>,
}

/// Port for preferences. Both adapters share one contract test suite.
#[async_trait]
pub trait PreferencesRepository: Send + Sync {
    /// Returns the stored preferences with defaults for anything missing.
    async fn load(&self) -> Result<Preferences, RepositoryError>;
    /// Validates and applies `patch` atomically and returns the result. A rejected patch
    /// (`InvalidInput`) changes nothing.
    async fn update(&self, patch: &PreferencesPatch) -> Result<Preferences, RepositoryError>;
}

impl PreferencesPatch {
    pub(crate) fn validate(&self) -> Result<(), RepositoryError> {
        if let Some(language) = &self.language
            && (language.trim().is_empty() || language.chars().count() > MAX_LANGUAGE_CHARS)
        {
            return Err(RepositoryError::InvalidInput);
        }
        for section in [&self.provider, &self.shell, &self.retention, &self.chat]
            .into_iter()
            .flatten()
        {
            let small =
                serde_json::to_string(section).is_ok_and(|json| json.len() <= MAX_SECTION_BYTES);
            if !section.is_object() || !small {
                return Err(RepositoryError::InvalidInput);
            }
        }
        Ok(())
    }
}

impl Preferences {
    /// Builds preferences from stored `(key, json)` rows, ignoring unknown keys and values of
    /// the wrong shape.
    pub(crate) fn from_rows<'a>(rows: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut preferences = Self::default();
        for (key, json) in rows {
            let Ok(value) = serde_json::from_str::<Value>(json) else {
                continue;
            };
            match key {
                "language" => {
                    if let Some(language) = value.as_str().filter(|l| !l.trim().is_empty()) {
                        preferences.language = language.into();
                    }
                }
                "provider" if value.is_object() => preferences.provider = value,
                "shell" if value.is_object() => preferences.shell = value,
                "retention" if value.is_object() => preferences.retention = value,
                "chat" if value.is_object() => preferences.chat = value,
                _ => (),
            }
        }
        preferences
    }

    pub(crate) fn apply(&mut self, patch: &PreferencesPatch) {
        if let Some(language) = &patch.language {
            self.language = language.trim().into();
        }
        if let Some(provider) = &patch.provider {
            self.provider.clone_from(provider);
        }
        if let Some(shell) = &patch.shell {
            self.shell.clone_from(shell);
        }
        if let Some(retention) = &patch.retention {
            self.retention.clone_from(retention);
        }
        if let Some(chat) = &patch.chat {
            self.chat.clone_from(chat);
        }
    }
}

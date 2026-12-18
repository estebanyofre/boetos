use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::RepositoryError;

/// How the user rated a confirmed result (QUAL-06). The rating stays local: exporting the case
/// to the golden set is a separate, explicit operation outside this store
/// ([Seguridad](../../Docs/SECURITY_MODEL.md)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackRating {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Feedback {
    pub id: String,
    pub task_id: String,
    pub attempt_id: String,
    pub rating: FeedbackRating,
    pub reason: Option<String>,
    pub created_at: String,
    /// Set on every replacement of the rating for the same attempt.
    pub updated_at: String,
}

/// A new (or replacement) rating. `reason` is trimmed; empty becomes absent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NewFeedback {
    pub task_id: String,
    pub attempt_id: String,
    pub rating: FeedbackRating,
    #[serde(default)]
    #[ts(optional)]
    pub reason: Option<String>,
}

pub(crate) const MAX_REASON_CHARS: usize = 1000;

impl NewFeedback {
    /// Returns the reason to store: trimmed, or `None` when empty; `InvalidInput` when too long.
    pub(crate) fn clean_reason(&self) -> Result<Option<String>, RepositoryError> {
        match self
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        {
            None => Ok(None),
            Some(reason) => {
                let count = reason.chars().count();
                if count > MAX_REASON_CHARS {
                    return Err(RepositoryError::InvalidInput);
                }
                Ok(Some(reason.into()))
            }
        }
    }
}

/// Port for result ratings. One rating per attempt: saving again replaces the previous one.
#[async_trait]
pub trait FeedbackRepository: Send + Sync {
    /// Stores or replaces the rating of `attempt_id`. Fails with `NotFound` when the task or
    /// attempt does not exist or the attempt does not belong to the task.
    async fn save_feedback(&self, feedback: &NewFeedback) -> Result<Feedback, RepositoryError>;
    async fn feedback_for_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<Feedback>, RepositoryError>;
    /// Oldest first.
    async fn feedback_for_task(&self, task_id: &str) -> Result<Vec<Feedback>, RepositoryError>;
}

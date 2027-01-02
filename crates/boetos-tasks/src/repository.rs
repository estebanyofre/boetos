use std::fmt::Write;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    ActivityEvent, ActivitySnapshot, AttemptMetadata, StartTaskInput, StartedTask, Task,
    TaskHistoryCursor, Transition,
};

/// Number of recent tasks in a snapshot or a single older history page.
pub const TASK_HISTORY_PAGE_SIZE: usize = 50;

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("request_id already used for different input")]
    RequestConflict,
    #[error("an attempt is already active")]
    Busy,
    #[error("the task service is shutting down")]
    ShuttingDown,
    #[error("task or attempt not found")]
    NotFound,
    #[error("request_id and objective must not be blank")]
    InvalidInput,
    #[error("retry requires the original input")]
    RetryInputMismatch,
    #[error("repository error: {0}")]
    Storage(String),
}

pub struct Registration {
    pub ids: StartedTask,
    /// Absent for an idempotent replay; the service must not spawn the attempt.
    pub event: Option<ActivityEvent>,
}

/// Changes and their events commit together. `None` means no transition was allowed.
#[async_trait]
pub trait TaskRepository: Send + Sync {
    async fn register(
        &self,
        request_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError>;
    async fn retry(
        &self,
        task_id: &str,
        input: &StartTaskInput,
    ) -> Result<Registration, RepositoryError>;
    async fn transition(
        &self,
        attempt_id: &str,
        change: Transition,
    ) -> Result<Option<ActivityEvent>, RepositoryError>;
    /// Merges non-`None` fields into the attempt's metadata without an event or cursor change.
    /// Ignored once the attempt is terminal. The default implementation stores nothing.
    async fn record_metadata(
        &self,
        _attempt_id: &str,
        _metadata: &AttemptMetadata,
    ) -> Result<(), RepositoryError> {
        Ok(())
    }
    /// Like `transition`, but merges `metadata` in the same transaction when the transition is
    /// allowed. The default implementation drops the metadata.
    async fn transition_with_metadata(
        &self,
        attempt_id: &str,
        change: Transition,
        _metadata: &AttemptMetadata,
    ) -> Result<Option<ActivityEvent>, RepositoryError> {
        self.transition(attempt_id, change).await
    }
    /// Deletes terminal tasks whose last attempt ended before `cutoff` (RFC 3339 UTC), with
    /// their attempts, results, events and ratings, in one transaction of at most `limit` tasks:
    /// repeat until it returns none. Active tasks and those of a pinned conversation are never
    /// purged. Messages are linked to conversations, not to tasks ([DER](../../Docs/DER.md)),
    /// so none are removed here. Returns one tombstone per purged task, to publish to live
    /// clients. The default implementation purges nothing.
    async fn purge_history_before(
        &self,
        _cutoff: &str,
        _limit: u32,
    ) -> Result<Vec<ActivityEvent>, RepositoryError> {
        Ok(Vec::new())
    }
    async fn recover(&self) -> Result<Vec<ActivityEvent>, RepositoryError>;
    /// Deletes terminal tasks and their history, returning a tombstone for live clients.
    async fn delete_task(&self, task_id: &str) -> Result<ActivityEvent, RepositoryError>;
}

#[async_trait]
pub trait ActivityReader: Send + Sync {
    async fn get_task(&self, task_id: &str) -> Result<Option<Task>, RepositoryError>;
    /// Reads the newest page and any older active tasks with the current event cursor.
    async fn snapshot(&self) -> Result<ActivitySnapshot, RepositoryError>;
    /// Reads the next page strictly before the `(created_at, id)` boundary, newest first.
    /// The event cursor is from the same view as the tasks.
    async fn task_history_before(
        &self,
        before: TaskHistoryCursor,
    ) -> Result<ActivitySnapshot, RepositoryError>;
}

/// Both ports must observe the same store.
pub trait TaskStore: TaskRepository + ActivityReader {}
impl<T: TaskRepository + ActivityReader> TaskStore for T {}

/// Both profile and catalog ports must observe the same store.
pub trait ProfileCatalogStore: crate::ProfileRepository + crate::CatalogRepository {}
impl<T: crate::ProfileRepository + crate::CatalogRepository> ProfileCatalogStore for T {}

pub(crate) fn fingerprint(input: &StartTaskInput) -> Result<String, RepositoryError> {
    fn canonical(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.sort_keys();
                for (_, value) in map {
                    canonical(value);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(canonical),
            _ => (),
        }
    }
    let mut input = serde_json::to_value(input).map_err(storage)?;
    canonical(&mut input);
    let bytes = serde_json::to_vec(&input).map_err(storage)?;
    let mut encoded = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut encoded, "{byte:02x}").map_err(storage)?;
    }
    Ok(encoded)
}

pub(crate) fn validate_request(
    request_id: &str,
    input: &StartTaskInput,
) -> Result<(), RepositoryError> {
    let key_is_invalid = input
        .retry_key
        .as_deref()
        .is_some_and(|key| key.trim().is_empty() || key.len() > MAX_RETRY_KEY);
    if request_id.trim().is_empty() || input.objective.trim().is_empty() || key_is_invalid {
        return Err(RepositoryError::InvalidInput);
    }
    Ok(())
}

const MAX_RETRY_KEY: usize = 200;

/// What a task remembers to judge a retry.
pub(crate) struct RetryBasis<'a> {
    pub fingerprint: &'a str,
    pub objective: &'a str,
    pub retry_key: Option<&'a str>,
}

/// With a key, the objective and key decide; otherwise the whole input must match.
pub(crate) fn retry_matches(
    basis: &RetryBasis<'_>,
    input: &StartTaskInput,
    fingerprint: &str,
) -> bool {
    match input.retry_key.as_deref() {
        Some(key) => basis.retry_key == Some(key) && basis.objective == input.objective,
        None => basis.fingerprint == fingerprint,
    }
}

pub(crate) fn storage(error: impl std::fmt::Display) -> RepositoryError {
    RepositoryError::Storage(error.to_string())
}

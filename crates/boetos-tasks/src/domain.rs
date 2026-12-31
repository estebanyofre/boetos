use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

pub const SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StartTaskInput {
    pub objective: String,
    /// Execution-only data. Only its fingerprint goes into the task history.
    #[serde(default)]
    pub payload: Value,
    /// Stable discriminant for retries. When present, `retry_task` accepts any payload as long
    /// as the objective and this key match the original task; when absent, the whole input must
    /// match. It is not serialized when absent, so existing request fingerprints stay valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub retry_key: Option<String>,
}

impl StartTaskInput {
    pub fn new(objective: impl Into<String>) -> Self {
        Self {
            objective: objective.into(),
            payload: Value::Null,
            retry_key: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AttemptState {
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl AttemptState {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running | Self::Cancelling)
    }
}

/// Observable phase of a running attempt. Stages never change the transition
/// rules: they project what the executor is doing onto the UI and the avatar,
/// and they are persisted only while the attempt is `running`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    PreparingInput,
    Sending,
    Streaming,
    Verifying,
    Repairing,
    /// Supervised delegation (fase 4): the coordinator prepares the delegation
    /// plan locally, without any provider call. It never arms the provider
    /// inactivity watchdog.
    Planning,
    /// Subtasks are dispatched to delegated agents through the provider. A
    /// provider-call stage: the watchdog arms at stage entry, before the first
    /// fragment, so a silent provider fails the attempt.
    Delegating,
    /// The coordinator merges the subagent results through a provider call. A
    /// provider-call stage like `Delegating`.
    Consolidating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    AuthRequired,
    UsageLimited,
    ProviderTimeout,
    ProviderUnavailable,
    ContextExceeded,
    ContentRejected,
    InvalidOutput,
    AttemptTimeout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TaskResult {
    pub output_schema_version: u16,
    pub summary: String,
    pub result: Value,
    pub references: Value,
    pub validation: Value,
    pub omissions: Value,
}

impl TaskResult {
    pub fn summary(summary: impl Into<String>) -> Self {
        let summary = summary.into();
        Self {
            output_schema_version: 1,
            result: serde_json::json!({ "summary": summary }),
            summary,
            references: serde_json::json!([]),
            validation: serde_json::json!({}),
            omissions: serde_json::json!([]),
        }
    }
}

/// Reproducibility data for one attempt (QUAL-05). It never carries secrets or input content:
/// `sanitized` drops credential-like parameter keys and oversized values before persisting.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AttemptMetadata {
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub prompt_version: Option<String>,
    pub params: Option<Value>,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    /// Milliseconds from the start of execution to the first provider text.
    pub first_token_ms: Option<u32>,
    /// Milliseconds from the start of execution to the end of the attempt.
    pub duration_ms: Option<u32>,
}

const MAX_METADATA_TEXT: usize = 200;
const MAX_PARAMS_BYTES: usize = 8 * 1024;

impl AttemptMetadata {
    /// Overwrites each field that `patch` provides and keeps the rest.
    pub fn merge(&mut self, patch: &AttemptMetadata) {
        fn take<T: Clone>(slot: &mut Option<T>, patch: &Option<T>) {
            if patch.is_some() {
                slot.clone_from(patch);
            }
        }
        take(&mut self.provider_id, &patch.provider_id);
        take(&mut self.model, &patch.model);
        take(&mut self.prompt_version, &patch.prompt_version);
        take(&mut self.params, &patch.params);
        take(&mut self.input_tokens, &patch.input_tokens);
        take(&mut self.output_tokens, &patch.output_tokens);
        take(&mut self.first_token_ms, &patch.first_token_ms);
        take(&mut self.duration_ms, &patch.duration_ms);
    }

    /// Returns a copy that is safe to persist.
    pub fn sanitized(&self) -> Self {
        fn text(value: &Option<String>) -> Option<String> {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.chars().take(MAX_METADATA_TEXT).collect())
        }
        let params = self.params.clone().and_then(|mut params| {
            redact(&mut params);
            let small =
                serde_json::to_string(&params).is_ok_and(|json| json.len() <= MAX_PARAMS_BYTES);
            (small && !params.is_null()).then_some(params)
        });
        Self {
            provider_id: text(&self.provider_id),
            model: text(&self.model),
            prompt_version: text(&self.prompt_version),
            params,
            ..self.clone()
        }
    }
}

fn is_secret_key(key: &str) -> bool {
    let key: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    [
        "secret",
        "password",
        "passwd",
        "authorization",
        "credential",
        "bearer",
        "api_key",
        "apikey",
    ]
    .iter()
    .any(|word| key.contains(word))
        || key == "key"
        || key == "token"
        || key.ends_with("_key")
        || key.ends_with("_token")
}

fn redact(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !is_secret_key(key));
            map.values_mut().for_each(redact);
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        _ => (),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Attempt {
    pub id: String,
    pub number: u32,
    pub state: AttemptState,
    pub stage: Option<Stage>,
    pub error_code: Option<ErrorCode>,
    pub result: Option<TaskResult>,
    #[serde(default)]
    pub metadata: AttemptMetadata,
    pub created_at: String,
    pub ended_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Task {
    pub id: String,
    pub objective: String,
    pub created_at: String,
    /// Ascending attempt number. The last attempt determines the task state.
    pub attempts: Vec<Attempt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StartedTask {
    pub task_id: String,
    pub attempt_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    StateChanged,
    StageChanged,
    TaskDeleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ActivityEvent {
    #[ts(type = "number")]
    pub seq: i64,
    pub schema_version: u16,
    pub task_id: String,
    pub attempt_id: String,
    pub event_type: EventType,
    pub state: AttemptState,
    pub stage: Option<Stage>,
    pub message_key: String,
    pub message_args: Value,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TaskHistoryCursor {
    pub created_at: String,
    pub id: String,
}

impl From<&Task> for TaskHistoryCursor {
    /// Stable exclusive boundary even when the boundary task is later deleted.
    fn from(task: &Task) -> Self {
        Self {
            created_at: task.created_at.clone(),
            id: task.id.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ActivitySnapshot {
    pub schema_version: u16,
    #[ts(type = "number")]
    pub cursor: i64,
    pub tasks: Vec<Task>,
    // Exclusive boundary for the next page, if older tasks exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub history_before: Option<TaskHistoryCursor>,
}

#[derive(Clone, Debug)]
pub enum Transition {
    Run,
    Stage(Stage),
    CancelQueued,
    RequestCancellation,
    ConfirmCancellation,
    Complete(TaskResult),
    Fail(ErrorCode),
    Interrupt,
}

impl Attempt {
    pub(crate) fn queued(number: u32) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            number,
            state: AttemptState::Queued,
            stage: None,
            error_code: None,
            result: None,
            metadata: AttemptMetadata::default(),
            created_at: utc_now(),
            ended_at: None,
        }
    }

    pub(crate) fn apply(&mut self, change: Transition) -> Option<EventType> {
        use AttemptState::*;
        self.state = match (self.state, change) {
            (Queued, Transition::Run) => Running,
            (Queued, Transition::CancelQueued) => Cancelled,
            (Running, Transition::Stage(stage)) if self.stage != Some(stage) => {
                self.stage = Some(stage);
                return Some(EventType::StageChanged);
            }
            (Running, Transition::RequestCancellation) => Cancelling,
            (Cancelling, Transition::ConfirmCancellation) => Cancelled,
            (Running, Transition::Complete(result)) => {
                self.result = Some(result);
                Completed
            }
            (Running, Transition::Fail(error)) => {
                self.error_code = Some(error);
                Failed
            }
            (Queued | Running | Cancelling, Transition::Interrupt) => Interrupted,
            _ => return None,
        };
        if self.state != Running {
            self.stage = None;
        }
        if self.state.is_terminal() {
            self.ended_at = Some(utc_now());
        }
        Some(EventType::StateChanged)
    }
}

pub(crate) fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

impl ActivityEvent {
    pub(crate) fn new(task_id: &str, attempt: &Attempt, event_type: EventType) -> Self {
        let label = match event_type {
            EventType::StateChanged => match attempt.state {
                AttemptState::Queued => "queued",
                AttemptState::Running => "running",
                AttemptState::Cancelling => "cancelling",
                AttemptState::Completed => "completed",
                AttemptState::Failed => "failed",
                AttemptState::Cancelled => "cancelled",
                AttemptState::Interrupted => "interrupted",
            },
            EventType::StageChanged => match attempt.stage {
                Some(Stage::PreparingInput) => "preparing_input",
                Some(Stage::Sending) => "sending",
                Some(Stage::Streaming) => "streaming",
                Some(Stage::Verifying) => "verifying",
                Some(Stage::Repairing) => "repairing",
                Some(Stage::Planning) => "planning",
                Some(Stage::Delegating) => "delegating",
                Some(Stage::Consolidating) => "consolidating",
                None => "running",
            },
            EventType::TaskDeleted => "deleted",
        };
        Self {
            seq: 0,
            schema_version: SCHEMA_VERSION,
            task_id: task_id.into(),
            attempt_id: attempt.id.clone(),
            event_type,
            state: attempt.state,
            stage: attempt.stage,
            message_key: format!("task.{label}"),
            message_args: serde_json::json!({}),
            created_at: utc_now(),
        }
    }
}

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::{AttemptMetadata, ErrorCode, Stage, StartTaskInput, StartedTask, TaskResult};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StreamChunk {
    pub task_id: String,
    pub attempt_id: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug)]
pub struct ExecutorCapabilities {
    pub streaming: bool,
}

#[derive(Debug)]
pub enum ExecutionOutcome {
    /// The adapter has finished validating a successful result.
    Completed(TaskResult),
    Failed(ErrorCode),
    LostSession,
    /// Explicit acknowledgement that the executor stopped.
    Cancelled,
}

pub(crate) enum Observation {
    Stage(Stage),
    ProviderData(Option<String>),
    Metadata(AttemptMetadata),
}

#[derive(Clone)]
pub struct ExecutionObserver(pub(crate) mpsc::Sender<Observation>);

impl ExecutionObserver {
    pub async fn stage(&self, stage: Stage) -> bool {
        self.0.send(Observation::Stage(stage)).await.is_ok()
    }

    pub async fn provider_data(&self, text: Option<String>) -> bool {
        self.0.send(Observation::ProviderData(text)).await.is_ok()
    }

    /// Reports provider, model, prompt version and parameters when the attempt starts, and
    /// token usage when it ends. Fields left `None` keep their previous value. Never include
    /// secrets or input content; the service sanitizes but cannot recognize every secret.
    pub async fn metadata(&self, metadata: AttemptMetadata) -> bool {
        self.0.send(Observation::Metadata(metadata)).await.is_ok()
    }
}

pub struct ExecutionRequest {
    pub ids: StartedTask,
    pub input: StartTaskInput,
    pub observer: ExecutionObserver,
    pub cancellation: CancellationToken,
}

/// Implementations must be cooperative and safe to drop when the attempt ends.
/// Returning a late result is not acknowledgement of cancellation.
#[async_trait]
pub trait TaskExecutor: Send + Sync {
    fn capabilities(&self) -> ExecutorCapabilities;
    async fn execute(&self, request: ExecutionRequest) -> ExecutionOutcome;
}

/// A local simulator for integration tests driven by channels rather than clocks.
pub struct ControlledExecutor {
    runs: mpsc::Sender<ControlledRun>,
}

pub struct ControlledRun {
    pub task_id: String,
    pub attempt_id: String,
    pub input: StartTaskInput,
    pub observer: ExecutionObserver,
    cancellation: CancellationToken,
    outcome: oneshot::Sender<ExecutionOutcome>,
}

#[derive(Debug, thiserror::Error)]
#[error("the controlled run has ended")]
pub struct ControlledRunEnded;

impl ControlledExecutor {
    pub fn new() -> (Self, mpsc::Receiver<ControlledRun>) {
        let (runs, receiver) = mpsc::channel(1);
        (Self { runs }, receiver)
    }
}

impl ControlledRun {
    pub async fn cancelled(&self) {
        self.cancellation.cancelled().await;
    }

    pub fn finish(self, outcome: ExecutionOutcome) -> Result<(), ControlledRunEnded> {
        self.outcome.send(outcome).map_err(|_| ControlledRunEnded)
    }
}

#[async_trait]
impl TaskExecutor for ControlledExecutor {
    fn capabilities(&self) -> ExecutorCapabilities {
        ExecutorCapabilities { streaming: true }
    }

    async fn execute(&self, request: ExecutionRequest) -> ExecutionOutcome {
        let (outcome, response) = oneshot::channel();
        let run = ControlledRun {
            task_id: request.ids.task_id,
            attempt_id: request.ids.attempt_id,
            input: request.input,
            observer: request.observer,
            cancellation: request.cancellation,
            outcome,
        };
        if self.runs.send(run).await.is_err() {
            return ExecutionOutcome::LostSession;
        }
        response.await.unwrap_or(ExecutionOutcome::LostSession)
    }
}

const STEP_DELAY: Duration = Duration::from_millis(400);

/// Offline demo for the desktop profile. It exercises streaming and validation stages.
#[derive(Default)]
pub struct SimulatedExecutor;

#[async_trait]
impl TaskExecutor for SimulatedExecutor {
    fn capabilities(&self) -> ExecutorCapabilities {
        ExecutorCapabilities { streaming: true }
    }

    async fn execute(&self, request: ExecutionRequest) -> ExecutionOutcome {
        let run = async {
            let summary = format!("Simulación completada: {}", request.input.objective);
            let started = request
                .observer
                .metadata(AttemptMetadata {
                    provider_id: Some("simulated".into()),
                    model: Some("simulated-demo".into()),
                    prompt_version: Some("simulated-v1".into()),
                    params: Some(serde_json::json!({ "step_delay_ms": STEP_DELAY.as_millis() })),
                    ..AttemptMetadata::default()
                })
                .await;
            if !started {
                return ExecutionOutcome::LostSession;
            }
            for stage in [Stage::Sending, Stage::Streaming, Stage::Verifying] {
                if !request.observer.stage(stage).await {
                    return ExecutionOutcome::LostSession;
                }
                if stage == Stage::Streaming
                    && !request.observer.provider_data(Some(summary.clone())).await
                {
                    return ExecutionOutcome::LostSession;
                }
                tokio::time::sleep(STEP_DELAY).await;
            }
            // Rough counts (about four characters per token); the simulator has no tokenizer.
            let estimate = |text: &str| u32::try_from(text.chars().count().div_ceil(4)).ok();
            let usage = AttemptMetadata {
                input_tokens: estimate(&request.input.objective),
                output_tokens: estimate(&summary),
                ..AttemptMetadata::default()
            };
            if !request.observer.metadata(usage).await {
                return ExecutionOutcome::LostSession;
            }
            ExecutionOutcome::Completed(TaskResult::summary(summary))
        };
        tokio::select! {
            biased;
            _ = request.cancellation.cancelled() => ExecutionOutcome::Cancelled,
            result = run => result,
        }
    }
}

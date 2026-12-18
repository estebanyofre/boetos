use std::{collections::VecDeque, sync::Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{
    AttemptMetadata, CancellationToken, Destination, DraftBuffer, ModelProvider, PROMPT_VERSION,
    ProviderError, ProviderInfo, ReviewDraft, ReviewInput, ReviewTurn, TokenUsage, check_cancel,
};

/// An offline response captured as delta fragments. Contains only output and usage.
#[derive(Serialize, Deserialize)]
pub struct Recording {
    /// Raw text fragments in stream order (including malformed JSON for evals).
    pub fragments: Vec<String>,
    /// Original token counts if available.
    pub usage: Option<TokenUsage>,
}

/// Expected type of provider call in a recorded attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingTurn {
    /// Generate a group draft.
    Group,
    /// Repair a group draft.
    GroupRepair,
    /// Consolidate group results.
    Consolidation,
    /// Repair the consolidated draft.
    ConsolidationRepair,
}

/// One ordered reply in a multi-call recording.
#[derive(Serialize, Deserialize)]
pub struct RecordingStep {
    /// Expected call type.
    pub turn: RecordingTurn,
    /// Reply to replay.
    pub reply: Recording,
}

/// Offline adapter bound to one eval case.
pub struct RecordedProvider {
    info: ProviderInfo,
    responses: Responses,
}

enum Responses {
    Single {
        initial: Recording,
        repair: Option<Recording>,
    },
    Sequence(Mutex<VecDeque<RecordingStep>>),
}

impl RecordedProvider {
    /// Bind recordings selected by the eval runner; reject stale prompt versions.
    ///
    /// Choose the fixture by case and model before constructing the adapter.
    pub fn from_recordings(
        model: impl Into<String>,
        context_window: u32,
        prompt_version: &str,
        initial: Recording,
        repair: Option<Recording>,
    ) -> Result<Self, ProviderError> {
        Self::new(
            model.into(),
            context_window,
            prompt_version,
            Responses::Single { initial, repair },
        )
    }

    /// Bind a single-use ordered script for a complete grouped attempt.
    ///
    /// Create a fresh adapter for each run of a case. Calls that do not match
    /// the next scripted turn fail without consuming that recording.
    pub fn from_sequence(
        model: impl Into<String>,
        context_window: u32,
        prompt_version: &str,
        steps: Vec<RecordingStep>,
    ) -> Result<Self, ProviderError> {
        Self::new(
            model.into(),
            context_window,
            prompt_version,
            Responses::Sequence(Mutex::new(steps.into())),
        )
    }

    fn new(
        model: String,
        context_window: u32,
        prompt_version: &str,
        responses: Responses,
    ) -> Result<Self, ProviderError> {
        if model.trim().is_empty() || context_window == 0 || prompt_version != PROMPT_VERSION {
            return Err(ProviderError::InvalidConfiguration);
        }
        Ok(Self {
            info: ProviderInfo {
                destination: Destination::Offline,
                context_window,
                streaming: true,
                native_json_schema: false,
                metadata: AttemptMetadata {
                    provider: "recorded".into(),
                    model,
                    prompt_version: PROMPT_VERSION.into(),
                    params: None,
                },
            },
            responses,
        })
    }

    /// Scripted replies not yet consumed. A finished attempt should leave zero;
    /// anything else means the recording does not match the plan that ran.
    pub fn unused_steps(&self) -> usize {
        match &self.responses {
            Responses::Single { .. } => 0,
            Responses::Sequence(steps) => steps.lock().map_or(usize::MAX, |steps| steps.len()),
        }
    }

    fn play(
        &self,
        recording: &Recording,
        cancel: &CancellationToken,
        on_fragment: &mut (dyn for<'fragment> FnMut(&'fragment str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        let mut draft = DraftBuffer::default();
        for fragment in &recording.fragments {
            check_cancel(cancel)?;
            draft.push(fragment, None, on_fragment)?;
        }
        check_cancel(cancel)?;
        draft.finish(&self.info.metadata, None, recording.usage)
    }
}

#[async_trait]
impl ModelProvider for RecordedProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn review(
        &self,
        input: ReviewInput<'_>,
        cancel: &CancellationToken,
        on_fragment: &mut (dyn for<'fragment> FnMut(&'fragment str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        check_cancel(cancel)?;
        let turn = match input.turn {
            ReviewTurn::Initial => RecordingTurn::Group,
            ReviewTurn::Repair { .. } => RecordingTurn::GroupRepair,
            ReviewTurn::Consolidate { .. } => RecordingTurn::Consolidation,
            ReviewTurn::RepairConsolidation { .. } => RecordingTurn::ConsolidationRepair,
        };
        match &self.responses {
            Responses::Single { initial, repair } => {
                let reply = match turn {
                    RecordingTurn::Group => Some(initial),
                    RecordingTurn::GroupRepair => repair.as_ref(),
                    _ => None,
                };
                self.play(
                    reply.ok_or(ProviderError::InvalidConfiguration)?,
                    cancel,
                    on_fragment,
                )
            }
            Responses::Sequence(sequence) => {
                let step = {
                    let mut sequence = sequence
                        .lock()
                        .map_err(|_| ProviderError::InvalidConfiguration)?;
                    if sequence.front().map(|step| step.turn) != Some(turn) {
                        return Err(ProviderError::InvalidConfiguration);
                    }
                    sequence
                        .pop_front()
                        .ok_or(ProviderError::InvalidConfiguration)?
                };
                self.play(&step.reply, cancel, on_fragment)
            }
        }
    }
}

//! Rubric judge (`judge@1.0.0`): a second model scores a review against the diff.
//!
//! The diff and the evaluated response travel as data inside one `<judge_data>`
//! frame, exactly like the review prompt. The judge never sees `expected.json`.

use std::{collections::VecDeque, sync::Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    AttemptMetadata, CancellationToken, Destination, DraftBuffer, ProviderError, ProviderInfo,
    ReviewDraft, TokenUsage, check_cancel, prompt,
};

/// Version of the judge instructions, rubric and output schema.
pub const JUDGE_PROMPT_VERSION: &str = "judge@1.0.0";

pub(crate) const SYSTEM: &str = include_str!("../prompts/judge@1.0.0.txt");
pub(crate) const SCHEMA: &str = include_str!("../prompts/judge@1.0.0.schema.json");
pub(crate) const SCHEMA_NAME: &str = "judge_v1";

/// Longest rationale kept from the judge.
const MAX_RATIONALE_CHARS: usize = 600;

/// Everything the judge sees. All of it is untrusted data.
#[derive(Clone, Copy)]
pub struct JudgeInput<'a> {
    /// Language tag the evaluated response had to use.
    pub language: &'a str,
    /// The approved diff (manifest and numbered hunks) the response summarizes.
    pub diff: &'a str,
    /// The evaluated response, serialized as JSON.
    pub response: &'a str,
}

pub(crate) fn messages(input: JudgeInput<'_>) -> Value {
    let data = json!({
        "language": input.language,
        "diff": input.diff,
        "response": input.response,
    });
    json!([
        { "role": "system", "content": SYSTEM },
        { "role": "user", "content": prompt::frame("judge_data", &data) },
    ])
}

/// One scored response. Every dimension is an integer from 1 to 5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Judgement {
    /// Claims and citations are supported by the diff.
    pub accuracy: u8,
    /// The reader learns what changed and which risks matter.
    pub usefulness: u8,
    /// No filler or repetition.
    pub conciseness: u8,
    /// Short reason for the lowest score.
    pub rationale: String,
}

impl Judgement {
    /// Mean of the three dimensions.
    pub fn mean(&self) -> f64 {
        (f64::from(self.accuracy) + f64::from(self.usefulness) + f64::from(self.conciseness)) / 3.0
    }

    /// Lowest of the three dimensions.
    pub fn min(&self) -> u8 {
        self.accuracy.min(self.usefulness).min(self.conciseness)
    }
}

/// Parse and check a judge draft; anything off-contract is `InvalidOutput`.
pub fn parse_judgement(raw: &str) -> Result<Judgement, ProviderError> {
    let judgement: Judgement =
        serde_json::from_str(raw.trim()).map_err(|_| ProviderError::InvalidOutput)?;
    let in_range = |score: u8| (1..=5).contains(&score);
    if !in_range(judgement.accuracy)
        || !in_range(judgement.usefulness)
        || !in_range(judgement.conciseness)
        || judgement.rationale.trim().is_empty()
        || judgement.rationale.chars().count() > MAX_RATIONALE_CHARS
    {
        return Err(ProviderError::InvalidOutput);
    }
    Ok(judgement)
}

/// Port for the judge model. It is a different call from a review.
#[async_trait]
pub trait JudgeProvider: Send + Sync {
    /// Destination, model and the judge prompt version recorded with each score.
    fn info(&self) -> &ProviderInfo;

    /// Score one response. One attempt: there is no repair turn.
    async fn judge(
        &self,
        input: JudgeInput<'_>,
        cancel: &CancellationToken,
    ) -> Result<ReviewDraft, ProviderError>;
}

/// Offline judge that replays one recorded reply per call, in order.
pub struct RecordedJudge {
    info: ProviderInfo,
    replies: Mutex<VecDeque<String>>,
}

impl RecordedJudge {
    /// Bind the replies (raw JSON text) a replayed run will receive.
    pub fn new(model: impl Into<String>, replies: Vec<String>) -> Result<Self, ProviderError> {
        let model = model.into();
        if model.trim().is_empty() {
            return Err(ProviderError::InvalidConfiguration);
        }
        Ok(Self {
            info: ProviderInfo {
                destination: Destination::Offline,
                context_window: u32::MAX,
                streaming: true,
                native_json_schema: false,
                metadata: AttemptMetadata {
                    provider: "recorded".into(),
                    model,
                    prompt_version: JUDGE_PROMPT_VERSION.into(),
                    params: None,
                },
            },
            replies: Mutex::new(replies.into()),
        })
    }

    /// Replies not yet consumed.
    pub fn unused(&self) -> usize {
        self.replies
            .lock()
            .map_or(usize::MAX, |replies| replies.len())
    }
}

#[async_trait]
impl JudgeProvider for RecordedJudge {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn judge(
        &self,
        _input: JudgeInput<'_>,
        cancel: &CancellationToken,
    ) -> Result<ReviewDraft, ProviderError> {
        check_cancel(cancel)?;
        let reply = self
            .replies
            .lock()
            .map_err(|_| ProviderError::InvalidConfiguration)?
            .pop_front()
            .ok_or(ProviderError::InvalidConfiguration)?;
        let mut draft = DraftBuffer::default();
        draft.push(&reply, None, &mut |_| {})?;
        draft.finish(&self.info.metadata, None, None::<TokenUsage>)
    }
}

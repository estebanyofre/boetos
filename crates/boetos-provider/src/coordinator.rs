use std::sync::Arc;

use boetos_review::{
    CitationScope, ExclusionRules, Language, Omission, PreparationConfig, PreparationError,
    PreparedDiff, ReviewOutput, ValidatedReview, ValidationConfig, ValidationIssue,
    ValidationOutcome, prepare_diff, validate_response,
};
use serde::Serialize;
use thiserror::Error;

use crate::{
    CancellationToken, ModelProvider, ProviderError, ProviderInfo, ReviewDraft, ReviewInput,
    ReviewTurn, TokenUsage, check_cancel, prompt,
};

const CHAT_OVERHEAD: usize = 256;
const REPAIR_MARGIN: usize = 1024;

/// Exclusions and output checks applied to a review attempt.
#[derive(Debug, Clone)]
pub struct ReviewConfig {
    /// Editable input exclusions applied before any provider call.
    pub exclusions: ExclusionRules,
    /// Expected language and advisory length limit.
    pub validation: ValidationConfig,
}

impl ReviewConfig {
    /// Use the default exclusions and output length limit.
    pub fn new(language: Language) -> Self {
        Self {
            exclusions: ExclusionRules::default(),
            validation: ValidationConfig::new(language),
        }
    }
}

/// Plans review attempts against an explicitly configured provider.
pub struct ReviewCoordinator {
    provider: Arc<dyn ModelProvider>,
    config: ReviewConfig,
}

impl ReviewCoordinator {
    /// Bind the provider and review settings. No network or repository access.
    pub fn new(provider: Arc<dyn ModelProvider>, config: ReviewConfig) -> Self {
        Self { provider, config }
    }

    /// Filter and split the UTF-8 unified Git patch. Show the resulting plan to
    /// the user before running it. The plan keeps this exact provider instance.
    pub fn prepare(&self, patch: &str) -> Result<ReviewPlan, PreparationError> {
        let info = self.provider.info();
        let context = info.context_window as usize;
        let completion_budget = info
            .metadata
            .params
            .as_ref()
            .map_or((context / 4).min(4096), |params| {
                params.max_completion_tokens as usize
            });
        let schema_budget = if info.native_json_schema {
            prompt::SCHEMA.len()
        } else {
            0
        };
        let message_budget = context
            .checked_sub(completion_budget)
            .and_then(|available| available.checked_sub(schema_budget + CHAT_OVERHEAD))
            .ok_or(PreparationError::InvalidBudget)?;
        let language = language_tag(self.config.validation.language);
        let framing = message_bytes(Evidence::Diff("").input(language, None));
        let payload_budget = message_budget
            .checked_sub(framing + REPAIR_MARGIN)
            .ok_or(PreparationError::InvalidBudget)?;
        let mut preparation = PreparationConfig {
            context_tokens: payload_budget,
            reserved_tokens: 0,
            exclusions: self.config.exclusions.clone(),
        };
        let prepared = loop {
            let candidate = prepare_diff(patch, &preparation)?;
            if candidate.groups().iter().all(|group| {
                message_bytes(Evidence::Diff(group.input()).input(language, None))
                    <= message_budget - REPAIR_MARGIN / 4
            }) {
                break candidate;
            }
            // The exact wrapped input can be larger than the prepared text.
            // Repartition from the original patch so preparation still owns
            // the truncation report and the citation scope of each new group.
            preparation.context_tokens /= 2;
        };
        Ok(ReviewPlan {
            provider: Arc::clone(&self.provider),
            prepared,
            message_budget,
            validation: self.config.validation.clone(),
        })
    }
}

/// One single-use call bound to an immutable plan. The executor cannot substitute
/// another group, prompt, repair draft, model or destination.
pub struct AgentCall<'a> {
    provider: &'a dyn ModelProvider,
    input: ReviewInput<'a>,
    index: usize,
    group: &'a boetos_review::ReviewGroup,
}

impl AgentCall<'_> {
    /// Zero-based subtask within this attempt; a repair keeps its original index.
    pub fn index(&self) -> usize {
        self.index
    }

    /// Exact group from the privacy preview, for checking the grant before dispatch.
    pub fn group(&self) -> &boetos_review::ReviewGroup {
        self.group
    }

    /// Dispatch once after authorization. Forwards ephemeral fragments, propagates
    /// provider errors and discards late output if the child was cancelled.
    pub async fn send(
        self,
        child: &CancellationToken,
        emit: &mut (dyn for<'s> FnMut(&'s str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        let draft = tokio::select! {
            biased;
            () = child.cancelled() => return Err(ProviderError::Cancelled),
            result = self.provider.review(self.input, child, emit) => result?,
        };
        check_cancel(child)?;
        Ok(draft)
    }
}

/// Host boundary for scoped group execution. Consolidation stays in the coordinator.
#[async_trait::async_trait]
pub trait AgentExecutor: Send + Sync {
    /// Authorize this initial or repair call before sending it. Link cancellation
    /// to `parent`, forward ephemeral text to `emit`, and fail closed on denial.
    async fn execute(
        &self,
        call: AgentCall<'_>,
        parent: &CancellationToken,
        emit: &mut (dyn for<'s> FnMut(&'s str) + Send),
    ) -> Result<ReviewDraft, ProviderError>;
}

/// Prepared selection, exact sending destination, and the configured validator.
pub struct ReviewPlan {
    provider: Arc<dyn ModelProvider>,
    prepared: PreparedDiff,
    message_budget: usize,
    validation: ValidationConfig,
}

impl ReviewPlan {
    /// Provider and destination for approval and attempt metadata.
    pub fn provider_info(&self) -> &ProviderInfo {
        self.provider.info()
    }

    /// Groups, truncation and exclusions for the privacy preview.
    pub fn prepared(&self) -> &PreparedDiff {
        &self.prepared
    }

    /// Run the approved plan sequentially, validating each group before using it
    /// in consolidation. The caller owns the total attempt deadline.
    ///
    /// The callback is synchronous and should return promptly; fragments are
    /// ephemeral and grouped by call. This method performs at most one repair.
    pub async fn run(
        &self,
        cancel: &CancellationToken,
        on_event: impl for<'event> FnMut(ReviewEvent<'event>) + Send,
    ) -> Result<ReviewRun, ReviewError> {
        self.run_with(cancel, None, on_event).await
    }

    /// Execute groups sequentially through `agent`, with the same call budget,
    /// validation and cancellation semantics as [`Self::run`]. Any denied or
    /// failed group aborts the attempt before consolidation.
    pub async fn run_supervised(
        &self,
        cancel: &CancellationToken,
        agent: &dyn AgentExecutor,
        on_event: impl for<'event> FnMut(ReviewEvent<'event>) + Send,
    ) -> Result<ReviewRun, ReviewError> {
        self.run_with(cancel, Some(agent), on_event).await
    }

    /// Share the validation and repair budget between direct and delegated execution.
    async fn run_with(
        &self,
        cancel: &CancellationToken,
        agent: Option<&dyn AgentExecutor>,
        mut on_event: impl for<'event> FnMut(ReviewEvent<'event>) + Send,
    ) -> Result<ReviewRun, ReviewError> {
        check_cancel(cancel)?;
        let mut execution = Execution {
            plan: self,
            agent,
            cancel,
            on_event: &mut on_event,
            calls: Vec::new(),
            repaired: false,
        };
        let mut groups = Vec::with_capacity(self.prepared.groups().len());
        for (index, group) in self.prepared.groups().iter().enumerate() {
            groups.push(
                execution
                    .validate(Evidence::Diff(group.input()), group.scope(), Some(index))
                    .await?,
            );
        }
        let mut consolidated = None;
        let mut consolidation_over_budget = false;
        if groups.len() > 1 {
            let partials: Vec<_> = groups.iter().map(ValidatedReview::output).collect();
            let evidence = Evidence::Partials(&partials);
            if execution.fits(evidence.input(execution.language(), None)) {
                let scope = self.prepared.reduction_scope(
                    groups
                        .iter()
                        .flat_map(|group| group.references().keys().map(String::as_str)),
                );
                consolidated = Some(execution.validate(evidence, &scope, None).await?);
            } else {
                consolidation_over_budget = true;
            }
        }
        check_cancel(cancel)?;
        Ok(ReviewRun {
            groups,
            consolidated,
            consolidation_over_budget,
            omissions: self.prepared.omissions().to_vec(),
            calls: execution.calls,
        })
    }
}

/// Output of the complete review. Only locally validated results are returned.
#[derive(Debug)]
pub struct ReviewRun {
    /// Validated groups in source order, including all resolved references and
    /// validation reports. Empty when the selection contained no reviewable data.
    pub groups: Vec<ValidatedReview>,
    /// Validated overview for a divided diff when the partial reviews fit.
    /// Group reports remain available even if the overview cites fewer hunks.
    pub consolidated: Option<ValidatedReview>,
    /// The overview could not fit; show the validated groups as one review.
    pub consolidation_over_budget: bool,
    /// Exclusions and truncations from the original input, in preparation order.
    pub omissions: Vec<Omission>,
    /// Metrics in provider call order, including the repair when used.
    pub calls: Vec<CallMetrics>,
}

/// Identifies a specific call within an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallKind {
    /// Review a single group.
    Group {
        /// Zero-based index in `ReviewPlan::prepared().groups()`.
        index: usize,
        /// Whether this call is the attempt's repair.
        repair: bool,
    },
    /// Generate a consolidated overview.
    Consolidation {
        /// Whether this call is the attempt's repair.
        repair: bool,
    },
}

/// Recorded metrics for a completed provider call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CallMetrics {
    /// Call that produced these metrics.
    pub call: CallKind,
    /// Provider-reported tokens when available.
    pub usage: Option<TokenUsage>,
    /// Time to the first text fragment, in milliseconds.
    pub first_token_ms: Option<u64>,
    /// Provider call duration, in milliseconds.
    pub duration_ms: Option<u64>,
}

/// Transport and validation observations; the host maps these to task stages.
#[derive(Debug)]
pub enum ReviewEvent<'a> {
    /// About to send a call (including a repair, when flagged in `CallKind`).
    Sending(CallKind),
    /// Unverified text received for this call.
    Fragment {
        /// Source of the ephemeral text.
        call: CallKind,
        /// Text delta.
        text: &'a str,
    },
    /// Draft arrived; deterministic verification starts after this event.
    Verifying(CallMetrics),
}

/// Failure to complete the approved plan.
#[derive(Debug, Error)]
pub enum ReviewError {
    /// Classified provider error or local cancellation.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// No repair remains and the draft failed deterministic validation.
    #[error("invalid_output")]
    InvalidOutput {
        /// Failing call (the first call or its repair).
        call: CallKind,
        /// Deterministic checks that the draft failed.
        issues: Vec<String>,
    },
}

impl ReviewError {
    /// Stable code for the host's task error and recovery action.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Provider(error) => error.code(),
            Self::InvalidOutput { .. } => "invalid_output",
        }
    }
}

#[derive(Clone, Copy)]
enum Evidence<'a> {
    Diff(&'a str),
    Partials(&'a [&'a ReviewOutput]),
}

impl<'a> Evidence<'a> {
    fn input(self, language: &'a str, repair: Option<(&'a str, &'a [&'a str])>) -> ReviewInput<'a> {
        let (prepared_diff, turn) = match (self, repair) {
            (Self::Diff(diff), None) => (diff, ReviewTurn::Initial),
            (Self::Diff(diff), Some((previous_draft, diagnostics))) => (
                diff,
                ReviewTurn::Repair {
                    previous_draft,
                    diagnostics,
                },
            ),
            (Self::Partials(partials), None) => ("", ReviewTurn::Consolidate { partials }),
            (Self::Partials(partials), Some((previous_draft, diagnostics))) => (
                "",
                ReviewTurn::RepairConsolidation {
                    partials,
                    previous_draft,
                    diagnostics,
                },
            ),
        };
        ReviewInput {
            language,
            prepared_diff,
            turn,
        }
    }
}

struct Execution<'a> {
    plan: &'a ReviewPlan,
    agent: Option<&'a dyn AgentExecutor>,
    cancel: &'a CancellationToken,
    on_event: &'a mut (dyn for<'event> FnMut(ReviewEvent<'event>) + Send),
    calls: Vec<CallMetrics>,
    repaired: bool,
}

impl Execution<'_> {
    fn language(&self) -> &'static str {
        language_tag(self.plan.validation.language)
    }

    fn fits(&self, input: ReviewInput<'_>) -> bool {
        message_bytes(input) <= self.plan.message_budget
    }

    async fn validate(
        &mut self,
        evidence: Evidence<'_>,
        scope: &CitationScope,
        group: Option<usize>,
    ) -> Result<ValidatedReview, ReviewError> {
        let language = self.language();
        let initial_call = call_kind(group, false);
        let draft = self
            .call(evidence.input(language, None), initial_call)
            .await?;
        let repair = match validate_response(&draft.raw_json, scope, &self.plan.validation) {
            ValidationOutcome::Valid(result) => return Ok(result),
            ValidationOutcome::NeedsRepair(repair) => repair,
        };
        let issues = diagnostic_strings(repair.issues());
        if self.repaired {
            return Err(ReviewError::InvalidOutput {
                call: initial_call,
                issues,
            });
        }
        self.repaired = true;
        let diagnostics: Vec<_> = issues.iter().map(String::as_str).collect();
        let with_draft = evidence.input(language, Some((&draft.raw_json, &diagnostics)));
        let input = if self.fits(with_draft) {
            with_draft
        } else {
            // Preserve the scope and concrete diagnostics before the old draft.
            evidence.input(language, Some(("", &diagnostics)))
        };
        let repair_call = call_kind(group, true);
        let repaired = self.call(input, repair_call).await?;
        repair
            .finish(&repaired.raw_json)
            .map_err(|error| ReviewError::InvalidOutput {
                call: repair_call,
                issues: diagnostic_strings(&error.issues),
            })
    }

    async fn call(
        &mut self,
        input: ReviewInput<'_>,
        call: CallKind,
    ) -> Result<ReviewDraft, ReviewError> {
        check_cancel(self.cancel)?;
        if !self.fits(input) {
            return Err(ProviderError::ContextExceeded.into());
        }
        (self.on_event)(ReviewEvent::Sending(call));
        let mut on_fragment = |text: &str| {
            if !self.cancel.is_cancelled() {
                (self.on_event)(ReviewEvent::Fragment { call, text });
            }
        };
        let dispatch = async {
            if let (Some(agent), CallKind::Group { index, .. }) = (self.agent, call) {
                let group = self
                    .plan
                    .prepared
                    .groups()
                    .get(index)
                    .ok_or(ProviderError::InvalidConfiguration)?;
                if input.prepared_diff != group.input() {
                    return Err(ProviderError::InvalidConfiguration);
                }
                let request = AgentCall {
                    provider: self.plan.provider.as_ref(),
                    input,
                    index,
                    group,
                };
                agent.execute(request, self.cancel, &mut on_fragment).await
            } else {
                self.plan
                    .provider
                    .review(input, self.cancel, &mut on_fragment)
                    .await
            }
        };
        let draft = tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(ProviderError::Cancelled.into()),
            result = dispatch => result?,
        };
        check_cancel(self.cancel)?;
        let metrics = CallMetrics {
            call,
            usage: draft.usage,
            first_token_ms: draft.first_token_ms,
            duration_ms: draft.duration_ms,
        };
        self.calls.push(metrics);
        (self.on_event)(ReviewEvent::Verifying(metrics));
        check_cancel(self.cancel)?;
        Ok(draft)
    }
}

fn call_kind(group: Option<usize>, repair: bool) -> CallKind {
    match group {
        Some(index) => CallKind::Group { index, repair },
        None => CallKind::Consolidation { repair },
    }
}

fn language_tag(language: Language) -> &'static str {
    match language {
        Language::Spanish => "es",
        Language::English => "en",
    }
}

fn diagnostic_strings(issues: &[ValidationIssue]) -> Vec<String> {
    issues
        .iter()
        .map(|issue| serde_json::to_string(issue).unwrap_or_else(|_| format!("{issue:?}")))
        .collect()
}

fn message_bytes(input: ReviewInput<'_>) -> usize {
    prompt::SYSTEM.len() + prompt::user_message(input).len()
}

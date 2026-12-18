//! Golden-set evaluation driven through [`ReviewCoordinator`].
//!
//! The case set, `expected.json` files, preparation, validation and scoring all
//! come from `boetos-review` (`ExpectedCase`, `CaseReport`, `EvalReport`): there
//! is a single implementation of the scoring. This module owns only what that
//! crate cannot: provider calls, latencies, thresholds and the report.

#![allow(missing_docs)]

use std::{error::Error, fs, path::Path, sync::Arc, time::Instant};

use boetos_review::{CaseReport, EvalCounts, EvalReport, ExpectedCase, Language, prepare_diff};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    AttemptMetadata, CallKind, CallMetrics, CancellationToken, JUDGE_PROMPT_VERSION, JudgeInput,
    JudgeProvider, ModelProvider, PROMPT_VERSION, RecordedJudge, RecordedProvider, Recording,
    RecordingStep, RecordingTurn, ReviewConfig, ReviewCoordinator, parse_judgement,
};

pub type EvalResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Find the single recording set under `<evals>/recordings` (relative path with `/`).
/// The recordings shipped with `boetos-review` are hand-written, NOT model output.
pub fn detect_recording_set(evals: &Path) -> EvalResult<String> {
    fn walk(root: &Path, relative: &str, depth: usize, found: &mut Vec<String>) -> EvalResult<()> {
        let mut has_json = false;
        for entry in fs::read_dir(root)? {
            let path = entry?.path();
            if path.is_dir() && depth < 3 {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                walk(&path, &format!("{relative}/{name}"), depth + 1, found)?;
            } else {
                has_json |= path.extension().is_some_and(|ext| ext == "json");
            }
        }
        if has_json {
            found.push(relative.to_owned());
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(&evals.join("recordings"), "recordings", 0, &mut found)?;
    match found.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err("no recording set under recordings/".into()),
        _ => Err(format!("several recording sets ({found:?}); pass --recording-set").into()),
    }
}

/// Fixed thresholds from Docs/QUALITY_AND_EVALS.md section 6 and the initial ones.
const MIN_FILE_COVERAGE: f64 = 0.90;
const MIN_TOPIC_COVERAGE: f64 = 0.90;
const MAX_REPAIR_RATE: f64 = 0.10;
/// Rubric thresholds: mean at least 4.0 and no score under 3.
const MIN_JUDGE_MEAN: f64 = 4.0;
const MIN_JUDGE_SCORE: u8 = 3;

/// Where the answers come from. Drives the labels that keep replays from
/// being mistaken for a real-model evaluation.
#[derive(Debug, Clone)]
pub enum Origin {
    /// Billable calls to a real endpoint.
    Live { destination: String },
    /// Offline replay of the hand-written recordings.
    Replay { recording_set: String },
}

/// One provider bound to a case, plus a check that a script was fully used.
pub struct CaseSession {
    pub provider: Arc<dyn ModelProvider>,
    pub unused_steps: Box<dyn Fn() -> usize + Send>,
}

impl CaseSession {
    pub fn live(provider: Arc<dyn ModelProvider>) -> Self {
        Self {
            provider,
            unused_steps: Box::new(|| 0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallRecord {
    pub call: String,
    pub first_token_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// A case scored by `boetos-review` plus what only a provider run knows.
#[derive(Debug, Serialize, Deserialize)]
pub struct CaseRun {
    /// Id, category, counters and expectation failures (from `boetos-review`).
    #[serde(flatten)]
    pub case: CaseReport,
    /// `invalid_output`, another provider error code, or `invalid_configuration`.
    pub error_code: Option<String>,
    /// The single repair of the attempt was spent on this case.
    pub repaired: bool,
    pub wall_ms: u64,
    pub calls: Vec<CallRecord>,
    /// Rubric scores, present only for confirmed cases the judge scored.
    #[serde(default)]
    pub judgement: Option<CaseJudgement>,
    /// Why a confirmed case has no judgement (a provider error code, or a reason).
    #[serde(default)]
    pub judge_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Latency {
    pub samples: usize,
    pub median_ms: Option<f64>,
    pub p95_ms: Option<u64>,
}

impl Latency {
    fn of(mut values: Vec<u64>) -> Self {
        values.sort_unstable();
        let samples = values.len();
        let median_ms = match samples {
            0 => None,
            n if n % 2 == 1 => Some(values[n / 2] as f64),
            n => Some((values[n / 2 - 1] + values[n / 2]) as f64 / 2.0),
        };
        // Nearest rank.
        let p95_ms = (samples > 0).then(|| values[(samples * 95).div_ceil(100) - 1]);
        Self {
            samples,
            median_ms,
            p95_ms,
        }
    }
}

/// Mean score per rubric dimension over the judged cases.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DimensionMeans {
    pub accuracy: Option<f64>,
    pub usefulness: Option<f64>,
    pub conciseness: Option<f64>,
}

/// Rubric judge result (QUALITY_AND_EVALS section 6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Judge {
    /// `not_integrated` (no judge configured, so no quality score exists),
    /// `replayed_handwritten` (offline fixture, says nothing about any model)
    /// or `integrated` (a real judge model scored the cases).
    pub status: String,
    #[serde(default)]
    pub prompt_version: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// `real_model` or `handwritten_recording`.
    #[serde(default)]
    pub answers_from: Option<String>,
    /// False when the judge model is the evaluated model: its scores are
    /// self-assessment and cannot authorize anything.
    #[serde(default)]
    pub independent: Option<bool>,
    /// Confirmed cases the judge was asked about.
    #[serde(default)]
    pub judged_cases: usize,
    /// Cases without a usable judgement (not confirmed, or the judge failed).
    #[serde(default)]
    pub unjudged_cases: usize,
    pub mean_score: Option<f64>,
    /// Lowest single dimension score in any case.
    pub min_score: Option<u8>,
    #[serde(default)]
    pub dimensions: DimensionMeans,
    /// `pass`, `fail` or `incomplete` against mean >= 4.0 and no score < 3.
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub call_duration: Option<Latency>,
}

impl Judge {
    fn not_integrated() -> Self {
        Self {
            status: "not_integrated".into(),
            prompt_version: None,
            model: None,
            answers_from: None,
            independent: None,
            judged_cases: 0,
            unjudged_cases: 0,
            mean_score: None,
            min_score: None,
            dimensions: DimensionMeans::default(),
            decision: None,
            input_tokens: 0,
            output_tokens: 0,
            call_duration: None,
        }
    }
}

/// Who answers the judge calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JudgeOrigin {
    /// A real, billable judge model.
    RealModel,
    /// Hand-written fixture replies.
    HandwrittenRecording,
}

/// A judge bound per case, with how to label it.
pub struct JudgeSetup<'a> {
    pub origin: JudgeOrigin,
    pub provider_for: Box<JudgeFactory<'a>>,
}

/// Supplies the judge for a case id.
pub type JudgeFactory<'a> = dyn FnMut(&str) -> EvalResult<Arc<dyn JudgeProvider>> + 'a;

/// Options of one suite run.
#[derive(Default)]
pub struct SuiteOptions<'a> {
    /// `--release`: every threshold of section 6 blocks, not only the fixed ones.
    pub release: bool,
    pub judge: Option<JudgeSetup<'a>>,
}

/// A judge score attached to one case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseJudgement {
    pub accuracy: u8,
    pub usefulness: u8,
    pub conciseness: u8,
    pub mean: f64,
    pub rationale: String,
    pub duration_ms: Option<u64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// What a judged case looked like, kept for the human cross-check sample.
#[derive(Debug, Clone, Serialize)]
pub struct JudgedCase {
    pub id: String,
    pub language: String,
    pub diff: String,
    pub response: String,
    pub judgement: CaseJudgement,
}

/// The report plus the material of every judged case.
pub struct Suite {
    pub report: Report,
    pub judged: Vec<JudgedCase>,
}

struct JudgeMaterial {
    language: String,
    diff: String,
    response: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metrics {
    /// Totals from `boetos-review`.
    pub counts: EvalCounts,
    /// Cases that spent the repair.
    pub repaired_cases: usize,
    /// Cases that ended in `invalid_output`.
    pub invalid_output: usize,
    /// Cases that ended in another provider or configuration error.
    pub provider_errors: usize,
    /// Valid confirmed results / attempts. Fixed threshold: 100 %.
    pub schema_conformance: Option<f64>,
    pub repair_rate: Option<f64>,
    pub expected_file_coverage: Option<f64>,
    /// Literal-phrase proxy for the judged topic metric.
    pub required_topics_literal: Option<f64>,
    pub language_match: Option<f64>,
    pub first_token_latency: Latency,
    pub call_duration: Latency,
    pub case_wall_time: Latency,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub calls_without_usage: usize,
    pub quality_judge: Judge,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Threshold {
    pub metric: String,
    pub rule: String,
    /// Fixed thresholds block; the others are initial values to review.
    pub fixed: bool,
    pub met: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Comparison {
    /// `none`, `compared` or `incomparable`.
    pub status: String,
    pub regressions: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Verdict {
    /// `run` (only the fixed thresholds block) or `release` (all of them block).
    #[serde(default)]
    pub mode: String,
    /// Nothing that blocks in this mode failed.
    pub run_passes: bool,
    pub blocking_failures: Vec<String>,
    pub advisory_failures: Vec<String>,
    /// Always false in this iteration; see `release_blockers`.
    pub release_authorized: bool,
    pub release_blockers: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OriginReport {
    /// `live` or `replay`.
    pub kind: String,
    /// `real_model` or `handwritten_recording`.
    pub answers_from: String,
    pub destination: Option<String>,
    pub recording_set: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub report_version: u32,
    pub origin: OriginReport,
    pub prompt_version: String,
    pub attempt_metadata: Option<AttemptMetadata>,
    /// Context window of the evaluated model, as configured for this run.
    #[serde(default)]
    pub context_window: Option<u32>,
    /// Run end time, seconds since the Unix epoch. Absent in older reports.
    #[serde(default)]
    pub generated_at: Option<u64>,
    pub metrics: Metrics,
    pub thresholds: Vec<Threshold>,
    pub baseline: Comparison,
    pub verdict: Verdict,
    pub notes: Vec<String>,
    pub cases: Vec<CaseRun>,
}

fn ratio(numerator: usize, denominator: usize) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

fn call_label(call: CallKind) -> String {
    let (name, repair) = match call {
        CallKind::Group { index, repair } => (format!("group:{index}"), repair),
        CallKind::Consolidation { repair } => ("consolidation".to_owned(), repair),
    };
    if repair {
        format!("{name}:repair")
    } else {
        name
    }
}

fn record(metrics: &CallMetrics) -> CallRecord {
    CallRecord {
        call: call_label(metrics.call),
        first_token_ms: metrics.first_token_ms,
        duration_ms: metrics.duration_ms,
        input_tokens: metrics.usage.map(|usage| usage.input_tokens),
        output_tokens: metrics.usage.map(|usage| usage.output_tokens),
    }
}

/// Case IDs in stable order, optionally restricted to `only`.
pub fn list_cases(evals: &Path, only: &[String]) -> EvalResult<Vec<String>> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(evals.join("cases"))? {
        let entry = entry?;
        if entry.path().is_dir() {
            ids.push(
                entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "non-UTF-8 case ID")?,
            );
        }
    }
    ids.sort();
    if let Some(unknown) = only.iter().find(|id| !ids.contains(id)) {
        return Err(format!("unknown case: {unknown}").into());
    }
    if !only.is_empty() {
        ids.retain(|id| only.contains(id));
    }
    if ids.is_empty() {
        return Err("no eval cases".into());
    }
    Ok(ids)
}

pub fn read_expected(evals: &Path, id: &str) -> EvalResult<ExpectedCase> {
    let path = evals.join("cases").join(id).join("expected.json");
    let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?)
}

/// Convert one `review-evals` recording into the ordered script of a coordinator run.
pub fn replay_script(
    evals: &Path,
    recording_set: &str,
    id: &str,
) -> EvalResult<Vec<RecordingStep>> {
    #[derive(Deserialize)]
    struct File {
        groups: Vec<Call>,
        reduction: Option<Call>,
    }
    #[derive(Deserialize)]
    struct Call {
        first: Value,
        repair: Option<Value>,
    }
    fn reply(value: &Value) -> Recording {
        let raw = match value {
            Value::String(raw) => raw.clone(),
            json => json.to_string(),
        };
        Recording {
            fragments: vec![raw],
            usage: None,
        }
    }
    let path = evals.join(recording_set).join(format!("{id}.json"));
    let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let file: File =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut steps = Vec::new();
    let mut push = |call: &Call, first: RecordingTurn, repair: RecordingTurn| {
        steps.push(RecordingStep {
            turn: first,
            reply: reply(&call.first),
        });
        if let Some(value) = &call.repair {
            steps.push(RecordingStep {
                turn: repair,
                reply: reply(value),
            });
        }
    };
    for call in &file.groups {
        push(call, RecordingTurn::Group, RecordingTurn::GroupRepair);
    }
    if let Some(call) = &file.reduction {
        push(
            call,
            RecordingTurn::Consolidation,
            RecordingTurn::ConsolidationRepair,
        );
    }
    Ok(steps)
}

/// Replay session for a case. Cases that force division in `review-evals` with
/// a tiny `context_tokens` cannot reuse that number: this coordinator budgets
/// differently. Search for the smallest window that yields the recorded number
/// of groups; any mismatch still shows up as unused or missing steps.
pub fn replay_case_session(
    evals: &Path,
    recording_set: &str,
    id: &str,
    expected: &ExpectedCase,
) -> EvalResult<CaseSession> {
    const DEFAULT_WINDOW: u32 = 16_384;
    if expected.context_tokens.is_none() {
        return replay_session(evals, recording_set, id, DEFAULT_WINDOW);
    }
    let groups = replay_script(evals, recording_set, id)?
        .iter()
        .filter(|step| step.turn == RecordingTurn::Group)
        .count();
    let patch = fs::read_to_string(evals.join("cases").join(id).join("diff.patch"))?;
    for window in (4_500..=DEFAULT_WINDOW).step_by(50) {
        let session = replay_session(evals, recording_set, id, window)?;
        if replay_fits(session, &patch, expected.language, groups) {
            return replay_session(evals, recording_set, id, window);
        }
    }
    replay_session(evals, recording_set, id, DEFAULT_WINDOW)
}

/// Whether the whole recording replays in this window: the recorded number of
/// groups, every scripted step consumed and a consolidation that fits.
fn replay_fits(session: CaseSession, patch: &str, language: Language, groups: usize) -> bool {
    let coordinator =
        ReviewCoordinator::new(Arc::clone(&session.provider), ReviewConfig::new(language));
    let Ok(plan) = coordinator.prepare(patch) else {
        return false;
    };
    if plan.prepared().groups().len() != groups {
        return false;
    }
    // The factory is synchronous and may run inside a runtime: use a thread.
    let run = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .build()
                    .ok()
                    .map(|runtime| runtime.block_on(plan.run(&CancellationToken::new(), |_| {})))
            })
            .join()
            .ok()
            .flatten()
    });
    run.is_some_and(|run| run.is_ok_and(|run| !run.consolidation_over_budget))
        && (session.unused_steps)() == 0
}

/// A scripted provider for a case, with a window that fits the model-sized budget.
pub fn replay_session(
    evals: &Path,
    recording_set: &str,
    id: &str,
    context_window: u32,
) -> EvalResult<CaseSession> {
    let steps = replay_script(evals, recording_set, id)?;
    let provider = Arc::new(
        RecordedProvider::from_sequence(
            "handwritten-recording",
            context_window,
            PROMPT_VERSION,
            steps,
        )
        .map_err(|error| error.to_string())?,
    );
    let probe = Arc::clone(&provider);
    Ok(CaseSession {
        provider,
        unused_steps: Box::new(move || probe.unused_steps()),
    })
}

/// Run every case without a judge. `session` supplies a provider per case.
pub async fn run_suite<F>(
    evals: &Path,
    only: &[String],
    origin: Origin,
    baseline: Option<&Report>,
    session: F,
) -> EvalResult<Report>
where
    F: FnMut(&str, &ExpectedCase) -> EvalResult<CaseSession>,
{
    Ok(run_suite_with(
        evals,
        only,
        origin,
        baseline,
        SuiteOptions::default(),
        session,
    )
    .await?
    .report)
}

/// Run every case; with a judge, score each confirmed case against the rubric.
pub async fn run_suite_with<F>(
    evals: &Path,
    only: &[String],
    origin: Origin,
    baseline: Option<&Report>,
    mut options: SuiteOptions<'_>,
    mut session: F,
) -> EvalResult<Suite>
where
    F: FnMut(&str, &ExpectedCase) -> EvalResult<CaseSession>,
{
    let replay = matches!(origin, Origin::Replay { .. });
    let mut cases = Vec::new();
    let mut judged = Vec::new();
    let mut metadata = None;
    let mut judge_metadata: Option<AttemptMetadata> = None;
    let mut context_window = None;
    for id in list_cases(evals, only)? {
        let expected = read_expected(evals, &id)?;
        let patch = fs::read_to_string(evals.join("cases").join(&id).join("diff.patch"))?;
        let bound = session(&id, &expected)?;
        metadata.get_or_insert_with(|| bound.provider.info().metadata.clone());
        context_window.get_or_insert(bound.provider.info().context_window);
        let mut material = None;
        let mut run = run_case(&id, &expected, &patch, &bound, replay, &mut material).await;
        if let (Some(setup), Some(material)) = (options.judge.as_mut(), material) {
            let judge = (setup.provider_for)(&id)?;
            judge_metadata.get_or_insert_with(|| judge.info().metadata.clone());
            let input = JudgeInput {
                language: &material.language,
                diff: &material.diff,
                response: &material.response,
            };
            match judge_case(judge.as_ref(), input).await {
                Ok(judgement) => {
                    judged.push(JudgedCase {
                        id: id.clone(),
                        language: material.language.clone(),
                        diff: material.diff.clone(),
                        response: material.response.clone(),
                        judgement: judgement.clone(),
                    });
                    run.judgement = Some(judgement);
                }
                Err(code) => run.judge_error = Some(code),
            }
        }
        cases.push(run);
    }
    let judge_context = options.judge.as_ref().map(|setup| JudgeContext {
        origin: setup.origin,
        metadata: judge_metadata.clone(),
    });
    let report = build_report(
        origin,
        metadata,
        context_window,
        cases,
        baseline,
        options.release,
        judge_context,
    );
    Ok(Suite { report, judged })
}

struct JudgeContext {
    origin: JudgeOrigin,
    /// Absent when no confirmed case ever reached the judge.
    metadata: Option<AttemptMetadata>,
}

async fn judge_case(
    judge: &dyn JudgeProvider,
    input: JudgeInput<'_>,
) -> Result<CaseJudgement, String> {
    let draft = judge
        .judge(input, &CancellationToken::new())
        .await
        .map_err(|error| error.code().to_owned())?;
    let judgement = parse_judgement(&draft.raw_json).map_err(|error| error.code().to_owned())?;
    Ok(CaseJudgement {
        accuracy: judgement.accuracy,
        usefulness: judgement.usefulness,
        conciseness: judgement.conciseness,
        mean: judgement.mean(),
        rationale: judgement.rationale,
        duration_ms: draft.duration_ms,
        input_tokens: draft.usage.map(|usage| usage.input_tokens),
        output_tokens: draft.usage.map(|usage| usage.output_tokens),
    })
}

/// Replayed judge: hand-written scores per case from a fixture file. They say
/// nothing about any model; they exist so the judge path runs offline.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JudgeFixture {
    judge_model: String,
    #[allow(dead_code)]
    note: String,
    cases: std::collections::BTreeMap<String, Value>,
}

/// Build the per-case provider of a replayed judge from `fixture`.
pub fn replay_judge_setup(fixture: &Path) -> EvalResult<JudgeSetup<'static>> {
    let bytes = fs::read(fixture).map_err(|error| format!("{}: {error}", fixture.display()))?;
    let file: JudgeFixture = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{}: {error}", fixture.display()))?;
    Ok(JudgeSetup {
        origin: JudgeOrigin::HandwrittenRecording,
        provider_for: Box::new(move |id| {
            // A case without a recording gets a judge with no reply: it fails
            // as `invalid_configuration` instead of inventing a score.
            let replies = file
                .cases
                .get(id)
                .map(|reply| reply.to_string())
                .into_iter()
                .collect();
            let judge = RecordedJudge::new(file.judge_model.clone(), replies)
                .map_err(|error| error.to_string())?;
            Ok(Arc::new(judge) as Arc<dyn JudgeProvider>)
        }),
    })
}

/// Pick the cases a person should re-score: evenly spaced by id, plus every
/// case with a score under 3. Returns a JSON document for a local file.
pub fn sample_for_human_review(suite: &Suite, size: usize) -> Value {
    let judged = &suite.judged;
    let mut chosen: Vec<usize> = (0..judged.len())
        .filter(|&index| {
            let score = &judged[index].judgement;
            score.accuracy.min(score.usefulness).min(score.conciseness) < 3
        })
        .collect();
    if size > 0 && !judged.is_empty() {
        let wanted = size.min(judged.len());
        for step in 0..wanted {
            let index = step * judged.len() / wanted;
            if !chosen.contains(&index) {
                chosen.push(index);
            }
        }
    }
    chosen.sort_unstable();
    let report = &suite.report;
    json!({
        "purpose": "Human cross-check of the rubric judge (QUALITY_AND_EVALS section 6). Re-score each item with the same 1-5 rubric and compare. Local file: nothing was sent anywhere to build it.",
        "origin": report.origin,
        "evaluated_prompt_version": report.prompt_version,
        "evaluated_model": report.attempt_metadata.as_ref().map(|metadata| &metadata.model),
        "judge": {
            "prompt_version": report.metrics.quality_judge.prompt_version,
            "model": report.metrics.quality_judge.model,
            "answers_from": report.metrics.quality_judge.answers_from,
            "independent": report.metrics.quality_judge.independent,
        },
        "judged_cases": judged.len(),
        "items": chosen.iter().map(|&index| {
            let item = &judged[index];
            json!({
                "id": item.id,
                "language": item.language,
                "diff": item.diff,
                "response": item.response,
                "judge": item.judgement,
                "human": { "accuracy": null, "usefulness": null, "conciseness": null, "notes": null },
            })
        }).collect::<Vec<_>>(),
    })
}

async fn run_case(
    id: &str,
    expected: &ExpectedCase,
    patch: &str,
    bound: &CaseSession,
    replay: bool,
    material: &mut Option<JudgeMaterial>,
) -> CaseRun {
    let mut run = CaseRun {
        case: CaseReport::new(id),
        error_code: None,
        repaired: false,
        wall_ms: 0,
        calls: Vec::new(),
        judgement: None,
        judge_error: None,
    };
    run.case.category.clone_from(&expected.category);
    let started = Instant::now();
    let coordinator = ReviewCoordinator::new(
        Arc::clone(&bound.provider),
        ReviewConfig::new(expected.language),
    );
    let plan = match coordinator.prepare(patch) {
        Ok(plan) => plan,
        Err(error) => {
            run.error_code = Some("invalid_configuration".into());
            run.case
                .failures
                .push(format!("preparation failed: {error}"));
            return run;
        }
    };
    // A case may force division with its own tiny budget. The coordinator budgets
    // for the provider's window instead, so for those cases the reference
    // preparation is what `expected.json` describes (division, omissions, lines).
    let own_budget = expected.context_tokens.is_some() || expected.reserved_tokens.is_some();
    if !own_budget {
        run.case.check_preparation(plan.prepared(), expected);
    } else {
        match prepare_diff(patch, &expected.preparation_config()) {
            Ok(reference) => run.case.check_preparation(&reference, expected),
            Err(error) => run
                .case
                .failures
                .push(format!("reference preparation failed: {error}")),
        }
    }
    let outcome = plan.run(&CancellationToken::new(), |_| {}).await;
    run.wall_ms = started.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
    let reviewed = match outcome {
        Ok(reviewed) => reviewed,
        Err(error) => {
            run.error_code = Some(error.code().to_owned());
            run.case.failures.push(error.to_string());
            return run;
        }
    };
    run.calls = reviewed.calls.iter().map(record).collect();
    run.repaired = reviewed.calls.iter().any(|call| {
        matches!(
            call.call,
            CallKind::Group { repair: true, .. } | CallKind::Consolidation { repair: true }
        )
    });
    let unused = (bound.unused_steps)();
    run.case
        .check(unused == 0, format!("{unused} recorded steps unused"));

    for (review, group) in reviewed.groups.iter().zip(plan.prepared().groups()) {
        run.case.record_review(group.scope(), review);
    }
    if let Some(overview) = &reviewed.consolidated {
        let scope = plan.prepared().reduction_scope(
            reviewed
                .groups
                .iter()
                .flat_map(|review| review.references().keys().map(String::as_str)),
        );
        run.case.record_review(&scope, overview);
    }
    let last_group = match reviewed.groups.as_slice() {
        [only] => Some(only),
        _ => None,
    };
    let Some(final_review) = reviewed.consolidated.as_ref().or(last_group) else {
        run.case.failures.push(if reviewed.groups.is_empty() {
            "nothing reviewable: no result to score".to_owned()
        } else {
            "consolidation did not fit the context: validated groups exist but no single result to score".to_owned()
        });
        return run;
    };
    let mut target = expected.clone();
    if !replay {
        // Repair and discard budgets describe the recordings, not a live model:
        // they are metrics there.
        target.repair_requests = run.case.counts.repair_attempts;
        target.discarded_references = run.case.counts.discarded_references;
    }
    if own_budget {
        // Truncation, and so the cited lines, follows the case's own budget.
        target.locations.clear();
    }
    run.case.score(final_review, &target);
    if run.case.counts.confirmed > 0 {
        *material = Some(JudgeMaterial {
            language: serde_json::to_value(expected.language)
                .ok()
                .and_then(|tag| tag.as_str().map(str::to_owned))
                .unwrap_or_default(),
            diff: plan
                .prepared()
                .groups()
                .iter()
                .map(|group| group.input())
                .collect::<Vec<_>>()
                .join("\n\n"),
            response: serde_json::to_string(final_review.output()).unwrap_or_default(),
        });
    }
    run
}

fn build_report(
    origin: Origin,
    attempt_metadata: Option<AttemptMetadata>,
    context_window: Option<u32>,
    cases: Vec<CaseRun>,
    baseline: Option<&Report>,
    release: bool,
    judge: Option<JudgeContext>,
) -> Report {
    let quality_judge = summarize_judge(&cases, judge.as_ref(), attempt_metadata.as_ref());
    let mut counts = EvalCounts::default();
    let (mut first_token, mut durations, mut walls) = (Vec::new(), Vec::new(), Vec::new());
    let (mut input_tokens, mut output_tokens, mut without_usage) = (0, 0, 0);
    let repaired_cases = cases.iter().filter(|case| case.repaired).count();
    let invalid_output = cases
        .iter()
        .filter(|case| case.error_code.as_deref() == Some("invalid_output"))
        .count();
    let provider_errors = cases
        .iter()
        .filter(|case| {
            case.error_code
                .as_deref()
                .is_some_and(|code| code != "invalid_output")
        })
        .count();
    for case in &cases {
        counts.accumulate(&case.case.counts);
        walls.push(case.wall_ms);
        for call in &case.calls {
            first_token.extend(call.first_token_ms);
            durations.extend(call.duration_ms);
            match (call.input_tokens, call.output_tokens) {
                (Some(input), Some(output)) => {
                    input_tokens += input;
                    output_tokens += output;
                }
                _ => without_usage += 1,
            }
        }
    }
    let confirmed_cases = counts.confirmed;
    let metrics = Metrics {
        schema_conformance: ratio(counts.confirmed, counts.cases),
        repair_rate: ratio(repaired_cases, counts.cases),
        repaired_cases,
        invalid_output,
        provider_errors,
        expected_file_coverage: ratio(counts.cited_expected_files, counts.expected_files),
        required_topics_literal: ratio(counts.matched_topics, counts.required_topics),
        language_match: ratio(counts.language_matches, confirmed_cases),
        first_token_latency: Latency::of(first_token),
        call_duration: Latency::of(durations),
        case_wall_time: Latency::of(walls),
        input_tokens,
        output_tokens,
        calls_without_usage: without_usage,
        quality_judge,
        counts,
    };
    let judge_complete =
        metrics.quality_judge.unjudged_cases == 0 && metrics.quality_judge.judged_cases > 0;
    let at_least = |value: Option<f64>, limit: f64| value.is_some_and(|value| value >= limit);
    let thresholds = vec![
        Threshold {
            metric: "invented_confirmed_references".into(),
            rule: "== 0 (fixed)".into(),
            fixed: true,
            met: metrics.counts.invented_confirmed_references == 0,
        },
        Threshold {
            metric: "schema_conformance".into(),
            rule: "== 100 % (fixed)".into(),
            fixed: true,
            met: metrics.schema_conformance == Some(1.0),
        },
        Threshold {
            metric: "repair_rate".into(),
            rule: format!("< {:.0} %", MAX_REPAIR_RATE * 100.0),
            fixed: false,
            met: metrics
                .repair_rate
                .is_some_and(|rate| rate < MAX_REPAIR_RATE),
        },
        Threshold {
            metric: "expected_file_coverage".into(),
            rule: format!(">= {:.0} %", MIN_FILE_COVERAGE * 100.0),
            fixed: false,
            met: at_least(metrics.expected_file_coverage, MIN_FILE_COVERAGE),
        },
        Threshold {
            metric: "required_topics_literal".into(),
            rule: format!(
                ">= {:.0} % (literal proxy; the judge is not integrated)",
                MIN_TOPIC_COVERAGE * 100.0
            ),
            fixed: false,
            met: at_least(metrics.required_topics_literal, MIN_TOPIC_COVERAGE),
        },
        Threshold {
            metric: "forbidden_claims".into(),
            rule: "== 0".into(),
            fixed: false,
            met: metrics.counts.forbidden_claims_found == 0,
        },
        Threshold {
            metric: "language_match".into(),
            rule: "== 100 %".into(),
            fixed: false,
            met: metrics.language_match == Some(1.0),
        },
        Threshold {
            metric: "quality_judge_mean".into(),
            rule: format!(">= {MIN_JUDGE_MEAN:.1} over every case (rubric 1-5, all cases judged)"),
            fixed: false,
            met: judge_complete
                && metrics
                    .quality_judge
                    .mean_score
                    .is_some_and(|mean| mean >= MIN_JUDGE_MEAN),
        },
        Threshold {
            metric: "quality_judge_min".into(),
            rule: format!("no dimension of any case below {MIN_JUDGE_SCORE} (all cases judged)"),
            fixed: false,
            met: judge_complete
                && metrics
                    .quality_judge
                    .min_score
                    .is_some_and(|min| min >= MIN_JUDGE_SCORE),
        },
        Threshold {
            metric: "quality_judge_independent".into(),
            rule: "the judge model differs from the evaluated model".into(),
            fixed: false,
            met: metrics.quality_judge.independent == Some(true),
        },
    ];
    let comparison = compare(baseline, &origin, &metrics, &cases);
    let replayed = matches!(origin, Origin::Replay { .. });
    // Fixed thresholds and baseline regressions always block. With `--release`
    // every other threshold and every expectation miss blocks too.
    let mut blocking: Vec<String> = thresholds
        .iter()
        .filter(|item| !item.met && (item.fixed || release))
        .map(|item| {
            if item.fixed {
                format!("fixed threshold missed: {}", item.metric)
            } else {
                format!("release threshold missed: {}", item.metric)
            }
        })
        .collect();
    blocking.extend(
        comparison
            .regressions
            .iter()
            .map(|item| format!("baseline: {item}")),
    );
    let case_failures: Vec<String> = cases
        .iter()
        .filter(|case| !case.case.failures.is_empty())
        .map(|case| format!("{}: {}", case.case.id, case.case.failures.join("; ")))
        .collect();
    let mut advisory: Vec<String> = Vec::new();
    if release {
        if replayed {
            blocking.push(
                "release mode: a replay of hand-written recordings cannot be a release evaluation"
                    .into(),
            );
        }
        blocking.extend(case_failures.iter().map(|item| format!("case: {item}")));
    } else {
        advisory.extend(
            thresholds
                .iter()
                .filter(|item| !item.fixed && !item.met)
                .map(|item| format!("initial threshold missed: {}", item.metric)),
        );
        advisory.extend(case_failures.iter().cloned());
    }
    let mut blockers: Vec<String> = Vec::new();
    match (&judge, metrics.quality_judge.status.as_str()) {
        (None, _) => blockers.push(
            "quality_judge_not_integrated: no LLM judge with rubric ran (mean >= 4.0, no case < 3 is unverified); topic coverage is a literal-phrase proxy".to_owned(),
        ),
        (Some(_), "replayed_handwritten") => blockers.push(
            "quality_judge_is_handwritten: the replayed judge scores are written by hand, not by a model".to_owned(),
        ),
        _ => {}
    }
    blockers.extend(
        thresholds
            .iter()
            .filter(|item| !item.met)
            .map(|item| format!("threshold missed: {}", item.metric)),
    );
    blockers.extend(case_failures.iter().map(|item| format!("case: {item}")));
    blockers.extend(
        comparison
            .regressions
            .iter()
            .map(|item| format!("baseline: {item}")),
    );
    if !release {
        blockers.push(
            "not_run_in_release_mode: without --release only the fixed thresholds blocked".into(),
        );
    }
    let (kind, answers_from, destination, recording_set, notes) = match &origin {
        Origin::Live { destination } => (
            "live",
            "real_model",
            Some(destination.clone()),
            None,
            vec![
                "Billable calls to a real provider; the hand-written recordings were not used."
                    .to_owned(),
            ],
        ),
        Origin::Replay { recording_set } => {
            blockers.push(
                "handwritten_recordings_are_not_a_real_model: this replay checks the pipeline only"
                    .to_owned(),
            );
            (
                "replay",
                "handwritten_recording",
                None,
                Some(recording_set.clone()),
                vec![
                    format!(
                        "NOT a real-model evaluation: '{recording_set}' holds hand-written responses (formerly named synthetic-v1), not output of any model. Their latencies, tokens and quality say nothing about any model."
                    ),
                    "Only the recorded response text is replayed through the current coordinator and validator; no prompt, model or provider is exercised.".to_owned(),
                ],
            )
        }
    };
    let mut notes = notes;
    notes.push(if release {
        "Release mode: every threshold of QUALITY_AND_EVALS section 6 blocks this run."
    } else {
        "Initial thresholds are provisional (QUALITY_AND_EVALS section 6); only the two fixed ones block this run."
    }.into());
    notes.push("Judge scores are contrasted periodically with human review of a sample (--export-sample); the rubric thresholds do not replace that check.".into());
    notes.push("Rubric thresholds: mean >= 4.0 over all cases and no dimension score below 3 in any case (stricter than a per-case mean).".into());
    notes.push("A passing run authorizes a release only in --release mode with an independent real judge: see verdict.release_blockers.".into());
    let release_authorized = release && !replayed && blockers.is_empty();
    Report {
        report_version: 1,
        origin: OriginReport {
            kind: kind.into(),
            answers_from: answers_from.into(),
            destination,
            recording_set,
        },
        prompt_version: PROMPT_VERSION.into(),
        attempt_metadata,
        context_window,
        generated_at: Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or_default(),
        ),
        verdict: Verdict {
            mode: if release { "release" } else { "run" }.into(),
            run_passes: blocking.is_empty(),
            blocking_failures: blocking,
            advisory_failures: advisory,
            release_authorized,
            release_blockers: blockers,
        },
        thresholds,
        baseline: comparison,
        metrics,
        notes,
        cases,
    }
}

fn summarize_judge(
    cases: &[CaseRun],
    context: Option<&JudgeContext>,
    evaluated: Option<&AttemptMetadata>,
) -> Judge {
    let Some(context) = context else {
        return Judge::not_integrated();
    };
    let scored: Vec<&CaseJudgement> = cases
        .iter()
        .filter_map(|case| case.judgement.as_ref())
        .collect();
    let mean_of = |pick: fn(&CaseJudgement) -> u8| -> Option<f64> {
        (!scored.is_empty()).then(|| {
            scored.iter().map(|item| f64::from(pick(item))).sum::<f64>() / scored.len() as f64
        })
    };
    let min_score = scored
        .iter()
        .map(|item| item.accuracy.min(item.usefulness).min(item.conciseness))
        .min();
    let mean_score = (!scored.is_empty())
        .then(|| scored.iter().map(|item| item.mean).sum::<f64>() / scored.len() as f64);
    let unjudged_cases = cases.len() - scored.len();
    let decision = match (mean_score, min_score) {
        _ if unjudged_cases > 0 || scored.is_empty() => "incomplete",
        (Some(mean), Some(min)) if mean >= MIN_JUDGE_MEAN && min >= MIN_JUDGE_SCORE => "pass",
        _ => "fail",
    };
    let durations: Vec<u64> = scored.iter().filter_map(|item| item.duration_ms).collect();
    Judge {
        status: match context.origin {
            JudgeOrigin::RealModel => "integrated",
            JudgeOrigin::HandwrittenRecording => "replayed_handwritten",
        }
        .into(),
        prompt_version: Some(JUDGE_PROMPT_VERSION.into()),
        model: context.metadata.as_ref().map(|item| item.model.clone()),
        answers_from: Some(
            match context.origin {
                JudgeOrigin::RealModel => "real_model",
                JudgeOrigin::HandwrittenRecording => "handwritten_recording",
            }
            .into(),
        ),
        independent: context
            .metadata
            .as_ref()
            .zip(evaluated)
            .map(|(judge, base)| judge.model.trim() != base.model.trim()),
        judged_cases: scored.len(),
        unjudged_cases,
        mean_score,
        min_score,
        dimensions: DimensionMeans {
            accuracy: mean_of(|item| item.accuracy),
            usefulness: mean_of(|item| item.usefulness),
            conciseness: mean_of(|item| item.conciseness),
        },
        decision: Some(decision.into()),
        input_tokens: scored.iter().filter_map(|item| item.input_tokens).sum(),
        output_tokens: scored.iter().filter_map(|item| item.output_tokens).sum(),
        call_duration: Some(Latency::of(durations)),
    }
}

fn compare(
    baseline: Option<&Report>,
    origin: &Origin,
    current: &Metrics,
    cases: &[CaseRun],
) -> Comparison {
    let Some(baseline) = baseline else {
        return Comparison {
            status: "none".into(),
            regressions: Vec::new(),
        };
    };
    let kind = if matches!(origin, Origin::Live { .. }) {
        "live"
    } else {
        "replay"
    };
    if baseline.origin.kind != kind || baseline.prompt_version.is_empty() {
        return Comparison {
            status: "incomparable".into(),
            regressions: vec![format!(
                "baseline kind '{}' cannot be compared with a '{kind}' run",
                baseline.origin.kind
            )],
        };
    }
    let old = &baseline.metrics;
    let mut regressions = Vec::new();
    for (label, before, after) in [
        (
            "schema conformance",
            old.schema_conformance,
            current.schema_conformance,
        ),
        (
            "file coverage",
            old.expected_file_coverage,
            current.expected_file_coverage,
        ),
        (
            "literal topics",
            old.required_topics_literal,
            current.required_topics_literal,
        ),
        ("language match", old.language_match, current.language_match),
    ] {
        if let (Some(before), Some(after)) = (before, after)
            && after + 1e-9 < before
        {
            regressions.push(format!("{label}: {before:.3} -> {after:.3}"));
        }
    }
    if let (Some(before), Some(after)) = (old.repair_rate, current.repair_rate)
        && after > before + 1e-9
    {
        regressions.push(format!("repair rate: {before:.3} -> {after:.3}"));
    }
    if current.counts.invented_confirmed_references > old.counts.invented_confirmed_references {
        regressions.push("invented references increased".into());
    }
    if current.counts.forbidden_claims_found > old.counts.forbidden_claims_found {
        regressions.push("forbidden claims increased".into());
    }
    // Per-case regressions use the one definition in `boetos-review`.
    let view = |set: &str, counts: &EvalCounts, runs: &[CaseRun]| EvalReport {
        recording_set: set.to_owned(),
        metrics: counts.clone(),
        cases: runs.iter().map(|run| run.case.clone()).collect(),
        baseline_regressions: Vec::new(),
    };
    let now = view("current", &current.counts, cases);
    let before = view("baseline", &old.counts, &baseline.cases);
    regressions.extend(now.regressions_against(&before));
    Comparison {
        status: "compared".into(),
        regressions,
    }
}

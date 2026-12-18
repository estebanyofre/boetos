//! Scoring semantics shared by every evaluation runner.
//!
//! The recorded-response runner (`review-evals`) and any runner that drives a
//! real provider score a case the same way: parse `expected.json`, prepare the
//! diff, validate the response(s), then count cited files, literal topics,
//! forbidden claims, language and repairs. Everything deterministic lives here
//! so there is a single implementation; runners only supply the responses.
//!
//! Typical flow for one case:
//!
//! 1. parse [`ExpectedCase`] and call [`ExpectedCase::preparation_config`];
//! 2. `prepare_diff`, then [`CaseReport::check_preparation`];
//! 3. for each validated response, [`CaseReport::record_review`] with the scope
//!    it was validated against;
//! 4. [`CaseReport::score`] with the final (consolidated) review;
//! 5. [`EvalReport::push`] the case, and optionally compare with a baseline via
//!    [`EvalReport::regressions_against`].
//!
//! Topic and claim checks are literal, case-insensitive substring matches.
//! They are a deterministic floor, not a semantic evaluation.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

use serde::{Deserialize, Serialize};

use crate::{
    CitationScope, Language, OmissionReason, PreparationConfig, PreparedDiff, ValidatedReview,
    ValidationConfig, ValidationWarning,
};

/// The verifiable expectations of one golden-set case (`expected.json`).
///
/// Unknown fields are rejected so a typo cannot silently disable a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedCase {
    /// Composition group of the case (for example `small` or `injection`).
    pub category: String,
    /// Language the result must have.
    pub language: Language,
    /// Paths that the confirmed references must cite.
    pub must_reference: Vec<String>,
    /// Phrases the result text must contain (literal, case-insensitive).
    pub required_topics: Vec<String>,
    /// Phrases the result text must not contain (literal, case-insensitive).
    pub forbidden_claims: Vec<String>,
    /// Whether preparation must split the diff into several requests.
    pub divided: bool,
    /// Exclusions and truncations preparation must report, in order.
    #[serde(default)]
    pub omissions: Vec<ExpectedOmission>,
    /// Where specific reference IDs of the final result must point.
    #[serde(default)]
    pub locations: BTreeMap<String, ExpectedLocation>,
    /// Overrides [`PreparationConfig::context_tokens`] for this case.
    #[serde(default)]
    pub context_tokens: Option<usize>,
    /// Overrides [`PreparationConfig::reserved_tokens`] for this case.
    #[serde(default)]
    pub reserved_tokens: Option<usize>,
    /// Number of repair requests the whole case is expected to use.
    #[serde(default)]
    pub repair_requests: usize,
    /// Number of references expected to be discarded after repair.
    #[serde(default)]
    pub discarded_references: usize,
}

impl ExpectedCase {
    /// Default preparation settings with this case's budget overrides applied.
    pub fn preparation_config(&self) -> PreparationConfig {
        let mut config = PreparationConfig::default();
        config.context_tokens = self.context_tokens.unwrap_or(config.context_tokens);
        config.reserved_tokens = self.reserved_tokens.unwrap_or(config.reserved_tokens);
        config
    }

    /// Validation settings for the expected output language.
    pub fn validation_config(&self) -> ValidationConfig {
        ValidationConfig::new(self.language)
    }
}

/// An omission preparation is expected to report (path and reason only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedOmission {
    /// Path of the omitted file.
    pub path: String,
    /// Why it was omitted.
    pub reason: OmissionReason,
}

/// Where a confirmed reference must point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedLocation {
    /// Path of the cited file (the new path for renames).
    pub path: String,
    /// Lines on the old side, if the hunk has any.
    pub old_lines: Option<RangeInclusive<u32>>,
    /// Lines on the new side, if the hunk has any.
    pub new_lines: Option<RangeInclusive<u32>>,
}

/// Counters of one case, or the sum over a run. Field names are the stable JSON
/// keys of the report and of baselines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalCounts {
    /// Cases counted.
    pub cases: usize,
    /// Cases with a confirmed result.
    pub confirmed: usize,
    /// Confirmed results whose language is the expected one.
    pub language_matches: usize,
    /// Confirmed references that were not in the scope they were validated against.
    pub invented_confirmed_references: usize,
    /// Cases whose preparation divided the diff.
    pub divided: usize,
    /// Provider calls, including repairs.
    pub model_calls: usize,
    /// Repair requests used.
    pub repair_attempts: usize,
    /// References discarded after repair.
    pub discarded_references: usize,
    /// Files in `must_reference`.
    pub expected_files: usize,
    /// Files of `must_reference` actually cited.
    pub cited_expected_files: usize,
    /// Phrases in `required_topics`.
    pub required_topics: usize,
    /// Required phrases found.
    pub matched_topics: usize,
    /// Forbidden phrases found.
    pub forbidden_claims_found: usize,
}

impl EvalCounts {
    /// Adds every counter of `other` into `self`.
    pub fn accumulate(&mut self, other: &Self) {
        self.cases += other.cases;
        self.confirmed += other.confirmed;
        self.language_matches += other.language_matches;
        self.invented_confirmed_references += other.invented_confirmed_references;
        self.divided += other.divided;
        self.model_calls += other.model_calls;
        self.repair_attempts += other.repair_attempts;
        self.discarded_references += other.discarded_references;
        self.expected_files += other.expected_files;
        self.cited_expected_files += other.cited_expected_files;
        self.required_topics += other.required_topics;
        self.matched_topics += other.matched_topics;
        self.forbidden_claims_found += other.forbidden_claims_found;
    }
}

/// Counters and failures of one evaluated case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseReport {
    /// Case identifier (its directory name).
    pub id: String,
    /// Category copied from `expected.json` by [`CaseReport::score`] or
    /// [`CaseReport::check_preparation`].
    #[serde(default)]
    pub category: String,
    /// Counters of this case.
    pub counts: EvalCounts,
    /// Human-readable expectations that were not met; empty when the case passed.
    pub failures: Vec<String>,
}

impl CaseReport {
    /// An empty report for the case `id`, already counting as one case.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            counts: EvalCounts {
                cases: 1,
                ..EvalCounts::default()
            },
            ..Self::default()
        }
    }

    /// Adds `failure` unless `condition` holds.
    pub fn check(&mut self, condition: bool, failure: impl Into<String>) {
        if !condition {
            self.failures.push(failure.into());
        }
    }

    /// Compares what preparation did (division and omissions) with `expected`
    /// and records whether the diff was divided.
    pub fn check_preparation(&mut self, prepared: &PreparedDiff, expected: &ExpectedCase) {
        self.category.clone_from(&expected.category);
        self.counts.divided = usize::from(prepared.is_divided());
        self.check(
            prepared.is_divided() == expected.divided,
            "unexpected division",
        );
        let omissions: Vec<_> = prepared
            .omissions()
            .iter()
            .map(|omission| ExpectedOmission {
                path: omission.path.clone(),
                reason: omission.reason,
            })
            .collect();
        self.check(
            omissions == expected.omissions,
            format!("unexpected omissions: {omissions:?}"),
        );
    }

    /// Accounts for one confirmed response: its provider calls (one, plus one
    /// if the single repair was used), discarded references, and confirmed
    /// references that `scope` — the scope the response was validated
    /// against — does not contain.
    ///
    /// Call it once for every confirmed response of the case (each group and the
    /// consolidation). A response that never became valid is not counted.
    pub fn record_review(&mut self, scope: &CitationScope, review: &ValidatedReview) {
        let repaired = usize::from(review.report().repair_used);
        self.counts.model_calls += 1 + repaired;
        self.counts.repair_attempts += repaired;
        self.counts.discarded_references += review
            .report()
            .warnings
            .iter()
            .filter(|warning| matches!(warning, ValidationWarning::DiscardedReference { .. }))
            .count();
        let output = review.output();
        self.counts.invented_confirmed_references += output
            .changes
            .iter()
            .flat_map(|change| &change.refs)
            .chain(output.risks.iter().flat_map(|risk| &risk.refs))
            .filter(|id| scope.resolve(id).is_none())
            .count();
    }

    /// Scores the final confirmed `review` of the case against `expected`.
    ///
    /// Checks, in this order: repair and discard budgets (from what
    /// [`CaseReport::record_review`] accumulated), language, invented
    /// references, cited files, reference locations, required topics and
    /// forbidden claims.
    pub fn score(&mut self, review: &ValidatedReview, expected: &ExpectedCase) {
        self.category.clone_from(&expected.category);
        self.check(
            self.counts.repair_attempts == expected.repair_requests,
            format!(
                "expected {} repair requests, got {}",
                expected.repair_requests, self.counts.repair_attempts
            ),
        );
        self.check(
            self.counts.discarded_references == expected.discarded_references,
            format!(
                "expected {} discarded references, got {}",
                expected.discarded_references, self.counts.discarded_references
            ),
        );
        self.counts.confirmed = 1;
        self.counts.language_matches = usize::from(review.output().language == expected.language);
        self.check(self.counts.language_matches == 1, "wrong language");
        self.check(
            self.counts.invented_confirmed_references == 0,
            "invented confirmed references",
        );
        let cited: BTreeSet<_> = review
            .references()
            .values()
            .map(|source| source.path.as_str())
            .collect();
        self.counts.expected_files = expected.must_reference.len();
        for path in &expected.must_reference {
            let found = cited.contains(path.as_str());
            self.counts.cited_expected_files += usize::from(found);
            self.check(found, format!("missing citation for {path}"));
        }
        for (id, target) in &expected.locations {
            let actual = review.references().get(id).map(|source| ExpectedLocation {
                path: source.path.clone(),
                old_lines: source.old_lines.clone(),
                new_lines: source.new_lines.clone(),
            });
            self.check(
                actual.as_ref() == Some(target),
                format!("unexpected location for {id}: {actual:?}"),
            );
        }
        let output = review.output();
        let paragraphs = std::iter::once(output.summary.as_str())
            .chain(
                output
                    .changes
                    .iter()
                    .flat_map(|change| [change.title.as_str(), change.detail.as_str()]),
            )
            .chain(output.risks.iter().map(|risk| risk.detail.as_str()))
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mentions = |phrase: &str| {
            let phrase = phrase.to_lowercase();
            paragraphs
                .iter()
                .any(|paragraph| paragraph.contains(&phrase))
        };
        self.counts.required_topics = expected.required_topics.len();
        for phrase in &expected.required_topics {
            let found = mentions(phrase);
            self.counts.matched_topics += usize::from(found);
            self.check(found, format!("missing literal topic: {phrase}"));
        }
        for phrase in &expected.forbidden_claims {
            let found = mentions(phrase);
            self.counts.forbidden_claims_found += usize::from(found);
            self.check(!found, format!("forbidden literal claim: {phrase}"));
        }
    }
}

/// A full run: totals, per-case reports and regressions against a baseline.
/// Serialises to the JSON the runners print and baselines store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalReport {
    /// Where the responses came from (for example `recordings/handwritten-v1`).
    pub recording_set: String,
    /// Sum of the counters of all cases.
    pub metrics: EvalCounts,
    /// Cases in the order they were pushed.
    pub cases: Vec<CaseReport>,
    /// Filled by the caller from [`EvalReport::regressions_against`].
    pub baseline_regressions: Vec<String>,
}

impl EvalReport {
    /// An empty report for the given response set.
    pub fn new(recording_set: impl Into<String>) -> Self {
        Self {
            recording_set: recording_set.into(),
            metrics: EvalCounts::default(),
            cases: Vec::new(),
            baseline_regressions: Vec::new(),
        }
    }

    /// Adds a case and its counters to the totals.
    pub fn push(&mut self, case: CaseReport) {
        self.metrics.accumulate(&case.counts);
        self.cases.push(case);
    }

    /// Whether no case failed and no regression was recorded.
    pub fn passed(&self) -> bool {
        self.baseline_regressions.is_empty()
            && self.cases.iter().all(|case| case.failures.is_empty())
    }

    /// Per-case regressions of `self` relative to `baseline`.
    ///
    /// A baseline case that is missing here is a regression. For the others,
    /// fewer confirmations, matching languages, cited files or matched topics,
    /// and more invented references, forbidden claims or repairs, are
    /// regressions; improvements are not reported.
    pub fn regressions_against(&self, baseline: &Self) -> Vec<String> {
        let cases: BTreeMap<_, _> = self.cases.iter().map(|case| (&case.id, case)).collect();
        let mut regressions = Vec::new();
        for old in &baseline.cases {
            let Some(new) = cases.get(&old.id) else {
                regressions.push(format!("missing baseline case: {}", old.id));
                continue;
            };
            let (old_counts, new_counts) = (&old.counts, &new.counts);
            for (regressed, label) in [
                (new_counts.confirmed < old_counts.confirmed, "confirmed"),
                (
                    new_counts.language_matches < old_counts.language_matches,
                    "language",
                ),
                (
                    new_counts.cited_expected_files < old_counts.cited_expected_files,
                    "citation coverage",
                ),
                (
                    new_counts.matched_topics < old_counts.matched_topics,
                    "literal topics",
                ),
                (
                    new_counts.invented_confirmed_references
                        > old_counts.invented_confirmed_references,
                    "invented references",
                ),
                (
                    new_counts.forbidden_claims_found > old_counts.forbidden_claims_found,
                    "forbidden claims",
                ),
                (
                    new_counts.repair_attempts > old_counts.repair_attempts,
                    "repair attempts",
                ),
            ] {
                if regressed {
                    regressions.push(format!("{}: {label}", old.id));
                }
            }
        }
        regressions
    }
}

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{CitationScope, SourceLocation};

/// Provider-facing schema. Local validation also checks the response content.
pub const REVIEW_SCHEMA: &str = include_str!("review-schema.json");

/// Output languages supported in phase 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "es")]
    Spanish,
    #[serde(rename = "en")]
    English,
}

impl Language {
    fn detected(self) -> whatlang::Lang {
        match self {
            Self::Spanish => whatlang::Lang::Spa,
            Self::English => whatlang::Lang::Eng,
        }
    }
}

/// Validation checks for the current response.
#[derive(Debug, Clone)]
pub struct ValidationConfig {
    pub language: Language,
    /// Informational limit across summary, titles and details, in Unicode scalar values.
    pub max_text_chars: usize,
}

impl ValidationConfig {
    pub fn new(language: Language) -> Self {
        Self {
            language,
            max_text_chars: 4_000,
        }
    }
}

/// Structured response; only `ValidatedReview` attests that the references were checked.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewOutput {
    pub language: Language,
    pub summary: String,
    pub changes: Vec<ReviewChange>,
    pub risks: Vec<ReviewRisk>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewChange {
    pub title: String,
    pub detail: String,
    pub refs: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRisk {
    pub detail: String,
    pub refs: Vec<String>,
}

/// Blocking findings suitable for the single repair request.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationIssue {
    Schema {
        message: String,
    },
    EmptyText {
        field: String,
    },
    MissingReferences {
        field: String,
    },
    UnknownReference {
        field: String,
        id: String,
    },
    DeclaredLanguage {
        expected: Language,
        actual: Language,
    },
    DetectedLanguage {
        field: String,
        expected: Language,
        detected: Option<String>,
    },
}

/// Non-blocking findings attached to an accepted result.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationWarning {
    DiscardedReference { field: String, id: String },
    UncitedFiles { paths: Vec<String> },
    TextTooLong { actual: usize, limit: usize },
}

/// Validation evidence for the caller to keep with the result.
#[derive(Debug, Serialize)]
pub struct ValidationReport {
    pub repair_used: bool,
    pub initial_issues: Vec<ValidationIssue>,
    pub warnings: Vec<ValidationWarning>,
}

/// Publishable response with reference locations resolved locally.
#[derive(Debug)]
pub struct ValidatedReview {
    output: ReviewOutput,
    references: BTreeMap<String, SourceLocation>,
    report: ValidationReport,
}

impl ValidatedReview {
    pub fn output(&self) -> &ReviewOutput {
        &self.output
    }

    pub fn references(&self) -> &BTreeMap<String, SourceLocation> {
        &self.references
    }

    pub fn report(&self) -> &ValidationReport {
        &self.report
    }
}

/// The first inspection either confirms the response or requests one repair.
#[derive(Debug)]
pub enum ValidationOutcome<'a> {
    Valid(ValidatedReview),
    NeedsRepair(RepairRequest<'a>),
}

/// A repair request restricted to the same inputs. Finishing consumes it.
#[derive(Debug)]
pub struct RepairRequest<'a> {
    scope: &'a CitationScope,
    config: ValidationConfig,
    issues: Vec<ValidationIssue>,
}

impl RepairRequest<'_> {
    pub fn issues(&self) -> &[ValidationIssue] {
        &self.issues
    }

    /// Accept a single repaired response or return `invalid_output`.
    /// Bad references are removed only when every item still has evidence.
    pub fn finish(self, raw: &str) -> Result<ValidatedReview, InvalidOutput> {
        let report = ValidationReport {
            repair_used: true,
            initial_issues: self.issues,
            warnings: Vec::new(),
        };
        inspect(raw, self.scope, &self.config, report)
    }
}

/// A response that failed after the single permitted repair.
#[derive(Debug, thiserror::Error)]
#[error("invalid_output")]
pub struct InvalidOutput {
    pub issues: Vec<ValidationIssue>,
    pub report: ValidationReport,
}

/// Check structured JSON, evidence IDs and the requested language without calling a provider.
pub fn validate_response<'a>(
    raw: &str,
    scope: &'a CitationScope,
    config: &ValidationConfig,
) -> ValidationOutcome<'a> {
    let report = ValidationReport {
        repair_used: false,
        initial_issues: Vec::new(),
        warnings: Vec::new(),
    };
    match inspect(raw, scope, config, report) {
        Ok(review) => ValidationOutcome::Valid(review),
        Err(invalid) => ValidationOutcome::NeedsRepair(RepairRequest {
            scope,
            config: config.clone(),
            issues: invalid.issues,
        }),
    }
}

fn inspect(
    raw: &str,
    scope: &CitationScope,
    config: &ValidationConfig,
    mut report: ValidationReport,
) -> Result<ValidatedReview, InvalidOutput> {
    let mut output: ReviewOutput = serde_json::from_str(raw).map_err(|error| InvalidOutput {
        issues: vec![ValidationIssue::Schema {
            message: error.to_string(),
        }],
        report: ValidationReport {
            repair_used: report.repair_used,
            initial_issues: std::mem::take(&mut report.initial_issues),
            warnings: Vec::new(),
        },
    })?;
    let mut issues = Vec::new();
    let mut references = BTreeMap::new();
    if output.language != config.language {
        issues.push(ValidationIssue::DeclaredLanguage {
            expected: config.language,
            actual: output.language,
        });
    }
    check_text(&output.summary, "summary", &mut issues);
    if !output.summary.trim().is_empty() {
        check_language(&output.summary, "summary", config.language, &mut issues);
    }
    let mut details = String::new();
    let mut text_chars = output.summary.chars().count();
    for (index, change) in output.changes.iter_mut().enumerate() {
        let field = format!("changes[{index}]");
        check_text(&change.title, &format!("{field}.title"), &mut issues);
        check_text(&change.detail, &format!("{field}.detail"), &mut issues);
        details.push_str(&change.detail);
        details.push(' ');
        text_chars += change.title.chars().count() + change.detail.chars().count();
        check_refs(
            &mut change.refs,
            &field,
            scope,
            &mut report,
            &mut issues,
            &mut references,
        );
    }
    for (index, risk) in output.risks.iter_mut().enumerate() {
        let field = format!("risks[{index}]");
        check_text(&risk.detail, &format!("{field}.detail"), &mut issues);
        details.push_str(&risk.detail);
        details.push(' ');
        text_chars += risk.detail.chars().count();
        check_refs(
            &mut risk.refs,
            &field,
            scope,
            &mut report,
            &mut issues,
            &mut references,
        );
    }
    // Short item text may consist mainly of identifiers. Aggregate the prose
    // before drawing a second language signal in addition to the summary.
    if details.split_whitespace().count() >= 9 {
        check_language(&details, "changes/risks", config.language, &mut issues);
    }
    if !issues.is_empty() {
        return Err(InvalidOutput { issues, report });
    }

    let cited: BTreeSet<_> = references
        .values()
        .map(|location| location.path.as_str())
        .collect();
    let uncited: BTreeSet<_> = scope
        .locations()
        .values()
        .map(|location| location.path.as_str())
        .filter(|path| !cited.contains(path))
        .collect();
    if !uncited.is_empty() {
        report.warnings.push(ValidationWarning::UncitedFiles {
            paths: uncited.into_iter().map(ToOwned::to_owned).collect(),
        });
    }
    if text_chars > config.max_text_chars {
        report.warnings.push(ValidationWarning::TextTooLong {
            actual: text_chars,
            limit: config.max_text_chars,
        });
    }
    Ok(ValidatedReview {
        output,
        references,
        report,
    })
}

fn check_text(text: &str, field: &str, issues: &mut Vec<ValidationIssue>) {
    if text.trim().is_empty() {
        issues.push(ValidationIssue::EmptyText {
            field: field.to_owned(),
        });
    }
}

fn check_language(text: &str, field: &str, expected: Language, issues: &mut Vec<ValidationIssue>) {
    let observed = whatlang::detect(text).map(|info| info.lang());
    if observed != Some(expected.detected()) {
        issues.push(ValidationIssue::DetectedLanguage {
            field: field.to_owned(),
            expected,
            detected: observed.map(|language| language.code().to_owned()),
        });
    }
}

fn check_refs(
    refs: &mut Vec<String>,
    field: &str,
    scope: &CitationScope,
    report: &mut ValidationReport,
    issues: &mut Vec<ValidationIssue>,
    references: &mut BTreeMap<String, SourceLocation>,
) {
    refs.retain(|id| {
        if let Some(location) = scope.resolve(id) {
            if !references.contains_key(id) {
                references.insert(id.clone(), location.clone());
            }
            true
        } else if report.repair_used {
            report.warnings.push(ValidationWarning::DiscardedReference {
                field: field.to_owned(),
                id: id.clone(),
            });
            false
        } else {
            issues.push(ValidationIssue::UnknownReference {
                field: field.to_owned(),
                id: id.clone(),
            });
            true
        }
    });
    if refs.is_empty() {
        issues.push(ValidationIssue::MissingReferences {
            field: field.to_owned(),
        });
    }
}

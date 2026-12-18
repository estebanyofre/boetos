//! Catalog of models allowed as defaults (MODEL-01 / QUAL-02).
//!
//! A model may be offered as a default only if a real `real-evals` run of the
//! current prompt passed every threshold of QUALITY_AND_EVALS section 6 with an
//! independent judge. [`catalog_entry`] extracts the entry from a run report or
//! returns every reason the run does not qualify; [`load_catalog`] refuses to
//! load a catalog with malformed or stale entries instead of ignoring them.
//! Local and cloud presets share this interface, so the host switches models
//! without changing anything else.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{OutputMode, PROMPT_VERSION, eval::Report};

/// Version of the catalog file format.
pub const CATALOG_VERSION: u32 = 1;

/// One evaluated model, safe to offer as a default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    /// Stable adapter identifier (`provider_id` of the evaluated run).
    pub provider_id: String,
    /// Model identifier as the endpoint expects it.
    pub model: String,
    /// Context window in tokens, as configured for the evaluated run.
    pub context_window: u32,
    /// Structured-output mode used by the evaluated run.
    pub output_mode: OutputMode,
    /// Prompt version the evaluation certified.
    pub prompt_version: String,
    /// Completion limit used by the evaluated run.
    pub max_completion_tokens: u32,
    /// End of the qualifying run, seconds since the Unix epoch.
    pub evaluated_at: u64,
    /// Summary of the QUALITY_AND_EVALS section 6 metrics of that run.
    pub metrics: CatalogMetrics,
}

/// Metrics summary kept with each entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogMetrics {
    /// Golden-set cases of the run.
    pub cases: usize,
    /// Valid results / attempts; fixed threshold requires 100 %.
    pub schema_conformance: Option<f64>,
    /// Confirmed references outside the manifest; fixed threshold requires 0.
    pub invented_confirmed_references: usize,
    /// Attempts that needed the repair.
    pub repair_rate: Option<f64>,
    /// `must_reference` files cited.
    pub expected_file_coverage: Option<f64>,
    /// Literal-phrase proxy for the judged topic metric.
    pub required_topics_literal: Option<f64>,
    /// Forbidden claims found; threshold requires 0.
    pub forbidden_claims_found: usize,
    /// Cases answering in the expected language.
    pub language_match: Option<f64>,
    /// Mean rubric score of the judge (threshold: >= 4.0).
    pub judge_mean: Option<f64>,
    /// Lowest dimension score of any case (threshold: >= 3).
    pub judge_min: Option<u8>,
}

/// A versioned catalog file. Loading refuses malformed or stale entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    /// File-format version; must be [`CATALOG_VERSION`].
    pub catalog_version: u32,
    /// Evaluated models, in insertion order.
    pub entries: Vec<CatalogEntry>,
}

impl Catalog {
    /// An empty catalog of the current version.
    pub fn new() -> Self {
        Self {
            catalog_version: CATALOG_VERSION,
            entries: Vec::new(),
        }
    }
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

/// Extract the catalog entry of a `real-evals` report, or every reason the run
/// does not qualify: only real (non-replay) runs in release mode, with an
/// integrated, independent judge, every section 6 threshold met, no blocking
/// failure, and evaluated with the current prompt and complete metadata.
pub fn catalog_entry(report: &Report) -> Result<CatalogEntry, Vec<String>> {
    let mut reasons = Vec::new();
    let mut require = |ok: bool, reason: String| {
        if !ok {
            reasons.push(reason);
        }
    };
    require(
        report.report_version == 1,
        format!("unsupported report_version {}", report.report_version),
    );
    require(
        report.origin.kind == "live",
        format!(
            "origin.kind '{}' is not a real run ({} answers)",
            report.origin.kind, report.origin.answers_from
        ),
    );
    require(
        report.origin.answers_from == "real_model",
        format!(
            "answers come from '{}', not a real model",
            report.origin.answers_from
        ),
    );
    require(
        report.verdict.mode == "release",
        format!(
            "run mode '{}' is not release (--release)",
            report.verdict.mode
        ),
    );
    require(
        report.verdict.run_passes,
        format!(
            "run has blocking failures: {}",
            report.verdict.blocking_failures.join("; ")
        ),
    );
    for item in &report.thresholds {
        require(
            item.met,
            format!("section 6 threshold not met: {}", item.metric),
        );
    }
    let judge = &report.metrics.quality_judge;
    require(
        judge.status == "integrated",
        format!("quality judge status is '{}'", judge.status),
    );
    require(
        judge.independent == Some(true),
        "the judge model is not independent of the evaluated model".into(),
    );
    require(
        report.prompt_version == PROMPT_VERSION,
        format!(
            "evaluated with prompt '{}', the current one is '{PROMPT_VERSION}'",
            report.prompt_version
        ),
    );
    let metadata = report.attempt_metadata.as_ref();
    require(metadata.is_some(), "report has no attempt metadata".into());
    if let Some(metadata) = metadata {
        require(
            !metadata.provider.trim().is_empty(),
            "attempt metadata has an empty provider".into(),
        );
        require(
            !metadata.model.trim().is_empty(),
            "attempt metadata has an empty model".into(),
        );
        require(
            metadata.params.is_some(),
            "attempt metadata has no generation params".into(),
        );
    }
    require(
        matches!(report.context_window, Some(window) if window > 0),
        "report has no context window of the evaluated run".into(),
    );
    require(
        report.metrics.counts.cases > 0,
        "the run covered no cases".into(),
    );
    let evaluated_at = report.generated_at;
    require(evaluated_at.is_some(), "report has no end timestamp".into());
    if !reasons.is_empty() {
        return Err(reasons);
    }
    let metadata = metadata.expect("checked above");
    let params = metadata.params.as_ref().expect("checked above");
    Ok(CatalogEntry {
        provider_id: metadata.provider.clone(),
        model: metadata.model.clone(),
        context_window: report.context_window.expect("checked above"),
        output_mode: params.output_mode,
        prompt_version: report.prompt_version.clone(),
        max_completion_tokens: params.max_completion_tokens,
        evaluated_at: evaluated_at.expect("checked above"),
        metrics: CatalogMetrics {
            cases: report.metrics.counts.cases,
            schema_conformance: report.metrics.schema_conformance,
            invented_confirmed_references: report.metrics.counts.invented_confirmed_references,
            repair_rate: report.metrics.repair_rate,
            expected_file_coverage: report.metrics.expected_file_coverage,
            required_topics_literal: report.metrics.required_topics_literal,
            forbidden_claims_found: report.metrics.counts.forbidden_claims_found,
            language_match: report.metrics.language_match,
            judge_mean: judge.mean_score,
            judge_min: judge.min_score,
        },
    })
}

/// Parse and validate a catalog file. Any malformed, stale or duplicate entry
/// fails the whole load: nothing is silently ignored.
pub fn load_catalog(bytes: &[u8]) -> Result<Catalog, String> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    validate(&catalog)?;
    Ok(catalog)
}

/// Read a catalog from disk, with the same strictness as [`load_catalog`].
pub fn read_catalog(path: &Path) -> Result<Catalog, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    load_catalog(&bytes)
}

/// Write a catalog as pretty JSON. Existing files are replaced whole; callers
/// keep the entries they loaded and only change what they intend to change.
pub fn save_catalog(path: &Path, catalog: &Catalog) -> Result<(), String> {
    validate(catalog)?;
    let mut json = serde_json::to_string_pretty(catalog).map_err(|error| error.to_string())?;
    json.push('\n');
    std::fs::write(path, json).map_err(|error| format!("{}: {error}", path.display()))
}

/// Add `entry` to the catalog at `path` without touching the other entries.
/// Same `provider_id` and `model` means a re-evaluation: the entry is replaced.
/// A file that does not exist yet is created.
pub fn upsert_entry(path: &Path, entry: CatalogEntry) -> Result<Catalog, String> {
    let mut catalog = if path.exists() {
        read_catalog(path)?
    } else {
        Catalog::new()
    };
    match catalog
        .entries
        .iter()
        .position(|item| item.provider_id == entry.provider_id && item.model == entry.model)
    {
        Some(position) => catalog.entries[position] = entry,
        None => catalog.entries.push(entry),
    }
    save_catalog(path, &catalog)?;
    Ok(catalog)
}

fn validate(catalog: &Catalog) -> Result<(), String> {
    if catalog.catalog_version != CATALOG_VERSION {
        return Err(format!(
            "catalog_version {} is not supported (expected {CATALOG_VERSION})",
            catalog.catalog_version
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for entry in &catalog.entries {
        let id = format!("{}/{}", entry.provider_id, entry.model);
        if entry.provider_id.trim().is_empty() || entry.model.trim().is_empty() {
            return Err(format!("entry '{id}' has an empty provider or model"));
        }
        if entry.context_window == 0 {
            return Err(format!("entry '{id}' has context_window 0"));
        }
        if entry.max_completion_tokens == 0 || entry.max_completion_tokens >= entry.context_window {
            return Err(format!("entry '{id}' has an invalid completion limit"));
        }
        if entry.prompt_version != PROMPT_VERSION {
            return Err(format!(
                "entry '{id}' was certified with prompt '{}' but this build uses '{PROMPT_VERSION}'",
                entry.prompt_version
            ));
        }
        if !seen.insert(id.clone()) {
            return Err(format!("duplicate entry '{id}'"));
        }
    }
    Ok(())
}

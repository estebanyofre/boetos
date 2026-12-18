//! Recorded-response runner. The scoring semantics live in `boetos_review`
//! (`ExpectedCase`, `CaseReport`, `EvalReport`); this file only reads the
//! cases and recordings and replays them through preparation and validation.

use std::{borrow::Cow, env, error::Error, fs, path::Path, process::ExitCode};

use boetos_review::{
    CaseReport, CitationScope, EvalReport, ExpectedCase, ValidatedReview, ValidationConfig,
    ValidationOutcome, prepare_diff, validate_response,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

// Respuestas escritas a mano: no provienen de ningún modelo ni de un prompt versionado.
const RECORDINGS: &str = "recordings/handwritten-v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    groups: Vec<RecordedCall>,
    reduction: Option<RecordedCall>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedCall {
    first: Value,
    repair: Option<Value>,
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("review-evals: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let baseline: Option<EvalReport> = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(flag), Some(path), None) if flag == "--baseline" => {
            Some(read_json(Path::new(&path))?)
        }
        _ => return Err("usage: review-evals [--baseline report.json]".into()),
    };
    let evals = Path::new(env!("CARGO_MANIFEST_DIR")).join("evals");
    let mut cases = fs::read_dir(evals.join("cases"))?.collect::<Result<Vec<_>, _>>()?;
    cases.retain(|case| case.path().is_dir());
    cases.sort_by_key(|case| case.file_name());
    if cases.is_empty() {
        return Err("no recorded eval cases".into());
    }

    let mut report = EvalReport::new(RECORDINGS);
    for entry in cases {
        let id = entry
            .file_name()
            .into_string()
            .map_err(|_| "non-UTF-8 case ID")?;
        let mut case = CaseReport::new(id);
        if let Err(error) = evaluate(&entry.path(), &evals.join(RECORDINGS), &mut case) {
            case.failures.push(error.to_string());
        }
        report.push(case);
    }
    if let Some(baseline) = baseline {
        report.baseline_regressions = report.regressions_against(&baseline);
    }
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    Ok(report.passed())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, Box<dyn Error>> {
    let result = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(serde_json::from_slice(&result).map_err(|error| format!("{}: {error}", path.display()))?)
}

fn evaluate(case: &Path, recordings: &Path, report: &mut CaseReport) -> Result<(), Box<dyn Error>> {
    let expected: ExpectedCase = read_json(&case.join("expected.json"))?;
    let recording: Recording = read_json(&recordings.join(format!("{}.json", report.id)))?;
    report.category.clone_from(&expected.category);
    let patch = fs::read_to_string(case.join("diff.patch"))?;
    let prepared = prepare_diff(&patch, &expected.preparation_config())?;
    report.check_preparation(&prepared, &expected);
    if prepared.groups().len() != recording.groups.len() || prepared.groups().is_empty() {
        return Err(format!(
            "{} prepared groups for {} recordings (expected at least one)",
            prepared.groups().len(),
            recording.groups.len()
        )
        .into());
    }
    let config = expected.validation_config();
    let mut reviews = Vec::new();
    for (group, call) in prepared.groups().iter().zip(&recording.groups) {
        reviews.push(replay(call, group.scope(), &config, report)?);
    }
    let review = match &recording.reduction {
        Some(call) if prepared.is_divided() => {
            let scope = prepared.reduction_scope(
                reviews
                    .iter()
                    .flat_map(|review| review.references().keys().map(String::as_str)),
            );
            replay(call, &scope, &config, report)?
        }
        None if !prepared.is_divided() => reviews.pop().ok_or("missing direct result")?,
        _ => return Err("reduction recording does not match the preparation plan".into()),
    };
    report.score(&review, &expected);
    Ok(())
}

fn replay(
    call: &RecordedCall,
    scope: &CitationScope,
    config: &ValidationConfig,
    report: &mut CaseReport,
) -> Result<ValidatedReview, Box<dyn Error>> {
    fn raw(value: &Value) -> Cow<'_, str> {
        match value {
            Value::String(raw) => raw.into(),
            json => json.to_string().into(),
        }
    }
    let review =
        match (
            validate_response(&raw(&call.first), scope, config),
            &call.repair,
        ) {
            (ValidationOutcome::Valid(review), None) => review,
            (ValidationOutcome::Valid(_), Some(_)) => return Err("unused repair recording".into()),
            (ValidationOutcome::NeedsRepair(repair), Some(response)) => repair
                .finish(&raw(response))
                .map_err(|error| format!("{error}: {:?}", error.issues))?,
            (ValidationOutcome::NeedsRepair(repair), None) => {
                return Err(format!("missing repair recording: {:?}", repair.issues()).into());
            }
        };
    report.record_review(scope, &review);
    Ok(review)
}

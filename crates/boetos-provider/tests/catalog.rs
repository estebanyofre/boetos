//! Catalog checks (MODEL-01 / QUAL-02). No network and no keys: the reports
//! that stand in for real runs use recorded answers, as in `real_evals.rs`.

use std::{path::PathBuf, process::Command, sync::Arc};

use boetos_provider::{
    GenerationParams, JudgeProvider, RecordedJudge,
    catalog::{
        CATALOG_VERSION, Catalog, CatalogEntry, CatalogMetrics, catalog_entry, load_catalog,
        read_catalog, save_catalog, upsert_entry,
    },
    eval::{
        JudgeOrigin, JudgeSetup, Origin, SuiteOptions, detect_recording_set, replay_case_session,
        run_suite_with,
    },
};
use serde_json::{Value, json};

fn evals() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../boetos-review/evals")
}

fn judge_of(model: &str, origin: JudgeOrigin, reply: &str) -> JudgeSetup<'static> {
    let (model, reply) = (model.to_owned(), reply.to_owned());
    JudgeSetup {
        origin,
        provider_for: Box::new(move |_| {
            let judge = RecordedJudge::new(model.clone(), vec![reply.clone()]).unwrap();
            Ok(Arc::new(judge) as Arc<dyn JudgeProvider>)
        }),
    }
}

const GOOD: &str = r#"{"accuracy":5,"usefulness":4,"conciseness":5,"rationale":"ok"}"#;
const WEAK: &str = r#"{"accuracy":2,"usefulness":4,"conciseness":5,"rationale":"invented claim"}"#;

/// Run one case through recorded answers labelled `live`, standing in for a
/// real billable run, and complete the fields only a real provider fills in.
async fn standin_report(
    release: bool,
    judge: Option<JudgeSetup<'static>>,
    case: &str,
    replay: bool,
) -> boetos_provider::eval::Report {
    let evals = evals();
    let set = detect_recording_set(&evals).unwrap();
    let origin = if replay {
        Origin::Replay {
            recording_set: set.clone(),
        }
    } else {
        Origin::Live {
            destination: "https://example.invalid".into(),
        }
    };
    let only = [case.to_owned()];
    let mut report = run_suite_with(
        &evals,
        &only,
        origin,
        None,
        SuiteOptions { release, judge },
        |id, expected| replay_case_session(&evals, &set, id, expected),
    )
    .await
    .unwrap()
    .report;
    // Fill what only a real run knows: generation params and the context window.
    if let Some(metadata) = report.attempt_metadata.as_mut() {
        metadata.params = Some(GenerationParams {
            output_mode: boetos_provider::OutputMode::JsonText,
            max_completion_tokens: 4096,
            include_usage: true,
        });
    }
    report.context_window = Some(16_384);
    report
}

async fn qualifying_report() -> boetos_provider::eval::Report {
    let report = standin_report(
        true,
        Some(judge_of("judge-model", JudgeOrigin::RealModel, GOOD)),
        "01-review-label",
        false,
    )
    .await;
    assert!(
        report.verdict.release_authorized,
        "{:#?}",
        (&report.verdict, &report.thresholds)
    );
    report
}

#[tokio::test]
async fn a_qualifying_run_yields_an_entry_with_the_evaluated_configuration() {
    let report = qualifying_report().await;
    let entry = catalog_entry(&report).unwrap();
    assert_eq!(entry.provider_id, "recorded");
    assert_eq!(entry.model, "handwritten-recording");
    assert_eq!(entry.context_window, 16_384);
    assert_eq!(entry.max_completion_tokens, 4096);
    assert_eq!(entry.prompt_version, report.prompt_version);
    assert_eq!(entry.evaluated_at, report.generated_at.unwrap());
    assert_eq!(entry.metrics.cases, 1);
    assert_eq!(entry.metrics.schema_conformance, Some(1.0));
    assert_eq!(entry.metrics.invented_confirmed_references, 0);
    assert!(entry.metrics.judge_mean.unwrap() >= 4.0 && entry.metrics.judge_min.unwrap() >= 3);
    // The entry round-trips through a catalog file.
    let mut catalog = Catalog::new();
    catalog.entries.push(entry.clone());
    let bytes = serde_json::to_vec_pretty(&catalog).unwrap();
    assert_eq!(load_catalog(&bytes).unwrap(), catalog);
}

#[tokio::test]
async fn non_qualifying_reports_list_their_reasons() {
    // A replay: not a real run and not release mode.
    let report = standin_report(true, None, "01-review-label", true).await;
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("not a real run")),
        "{reasons:?}"
    );
    assert!(reasons.iter().any(|reason| reason.contains("release")));

    // Real stand-in, judge without rubric: release mode cannot be reached.
    let report = standin_report(true, None, "01-review-label", false).await;
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("quality judge"))
    );

    // Judge is the evaluated model: not independent.
    let report = standin_report(
        true,
        Some(judge_of(
            "handwritten-recording",
            JudgeOrigin::RealModel,
            GOOD,
        )),
        "01-review-label",
        false,
    )
    .await;
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("not independent")),
        "{reasons:?}"
    );

    // A case scored under 3 fails a section 6 threshold.
    let report = standin_report(
        true,
        Some(judge_of("judge-model", JudgeOrigin::RealModel, WEAK)),
        "01-review-label",
        false,
    )
    .await;
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("quality_judge_min")),
        "{reasons:?}"
    );

    // Without --release: mode is 'run', so it never qualifies.
    let report = standin_report(
        false,
        Some(judge_of("judge-model", JudgeOrigin::RealModel, GOOD)),
        "01-review-label",
        false,
    )
    .await;
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(reasons.iter().any(|reason| reason.contains("--release")));

    // An older prompt version cannot certify anything.
    let mut report = qualifying_report().await;
    report.prompt_version = "diff_summary@1.0.0".into();
    let reasons = catalog_entry(&report).unwrap_err();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("diff_summary@1.0.0"))
    );

    // A missing context window or timestamp is a reason, not a panic.
    let mut report = qualifying_report().await;
    report.context_window = None;
    assert!(
        catalog_entry(&report)
            .unwrap_err()
            .iter()
            .any(|reason| reason.contains("context window"))
    );
    let mut report = qualifying_report().await;
    report.generated_at = None;
    assert!(
        catalog_entry(&report)
            .unwrap_err()
            .iter()
            .any(|reason| reason.contains("timestamp"))
    );
}

fn entry(id: &str, evaluated_at: u64) -> CatalogEntry {
    CatalogEntry {
        provider_id: "openai".into(),
        model: id.into(),
        context_window: 128_000,
        output_mode: boetos_provider::OutputMode::JsonSchema,
        prompt_version: boetos_provider::PROMPT_VERSION.into(),
        max_completion_tokens: 4096,
        evaluated_at,
        metrics: CatalogMetrics {
            cases: 30,
            schema_conformance: Some(1.0),
            invented_confirmed_references: 0,
            repair_rate: Some(0.0),
            expected_file_coverage: Some(1.0),
            required_topics_literal: Some(1.0),
            forbidden_claims_found: 0,
            language_match: Some(1.0),
            judge_mean: Some(4.5),
            judge_min: Some(4),
        },
    }
}

fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("boetos-catalog-{}-{name}", std::process::id()))
}

#[test]
fn upsert_adds_and_replaces_without_touching_other_entries() {
    let path = temp_file("upsert.json");
    let _ = std::fs::remove_file(&path);
    let first = entry("model-a", 100);
    let catalog = upsert_entry(&path, first.clone()).unwrap();
    assert_eq!(catalog.entries.len(), 1);
    // A different model is added next to the first one.
    let catalog = upsert_entry(&path, entry("model-b", 200)).unwrap();
    assert_eq!(catalog.entries.len(), 2);
    assert_eq!(catalog.entries[0], first);
    // Re-evaluating model-a replaces only that entry.
    let refreshed = entry("model-a", 300);
    let catalog = upsert_entry(&path, refreshed.clone()).unwrap();
    assert_eq!(catalog.entries.len(), 2);
    assert_eq!(catalog.entries[0], refreshed);
    // What is on disk matches what was returned.
    assert_eq!(read_catalog(&path).unwrap(), catalog);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn loading_rejects_malformed_stale_or_duplicate_entries() {
    let base = serde_json::to_value(Catalog {
        catalog_version: CATALOG_VERSION,
        entries: vec![entry("model-a", 100)],
    })
    .unwrap();
    let parse = |value: Value| load_catalog(serde_json::to_vec(&value).unwrap().as_slice());

    // Wrong format version.
    let mut broken = base.clone();
    broken["catalog_version"] = json!(CATALOG_VERSION + 1);
    let error = parse(broken).unwrap_err();
    assert!(error.contains("catalog_version"), "{error}");

    // Unknown fields are rejected, not ignored.
    let mut broken = base.clone();
    broken["entries"][0]["surprise"] = json!(true);
    assert!(parse(broken).is_err());

    // A stale prompt version: the entry expired with the old prompt.
    let mut broken = base.clone();
    broken["entries"][0]["prompt_version"] = json!("diff_summary@1.0.0");
    let error = parse(broken).unwrap_err();
    assert!(
        error.contains("model-a") && error.contains("prompt"),
        "{error}"
    );

    // Impossible limits.
    let mut broken = base.clone();
    broken["entries"][0]["context_window"] = json!(0);
    assert!(parse(broken).is_err());
    let mut broken = base.clone();
    broken["entries"][0]["max_completion_tokens"] = json!(128_000);
    assert!(parse(broken).is_err());

    // Duplicates are a data error: the load fails whole.
    let mut broken = base.clone();
    broken["entries"] = json!([broken["entries"][0], broken["entries"][0]]);
    let error = parse(broken).unwrap_err();
    assert!(error.contains("duplicate"), "{error}");

    // Not JSON at all.
    assert!(load_catalog(b"nope").is_err());
}

#[test]
fn saving_refuses_a_catalog_that_would_not_load() {
    let path = temp_file("save.json");
    let _ = std::fs::remove_file(&path);
    let mut catalog = Catalog::new();
    catalog.entries.push(entry("model-a", 100));
    catalog.entries.push(entry("model-a", 200));
    assert!(save_catalog(&path, &catalog).is_err());
    assert!(!path.exists(), "nothing was written");
}

#[test]
fn the_binary_does_not_emit_a_catalog_from_a_replay() {
    let path = temp_file("bin.json");
    let _ = std::fs::remove_file(&path);
    let run = Command::new(env!("CARGO_BIN_EXE_real-evals"))
        .arg("--replay")
        .arg("--emit-catalog")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2), "rejected before any call");
    assert!(
        !path.exists(),
        "{:#?}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_file(&path);
}

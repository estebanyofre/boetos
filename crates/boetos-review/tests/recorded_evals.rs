use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

fn baseline_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/baseline.json")
}

fn run_with_baseline(baseline: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_review-evals"))
        .arg("--baseline")
        .arg(baseline)
        .output()
        .unwrap()
}

fn report_of(run: &Output) -> Value {
    serde_json::from_slice(&run.stdout).unwrap_or_else(|error| {
        panic!(
            "invalid report ({error}); stderr: {}",
            String::from_utf8_lossy(&run.stderr)
        )
    })
}

#[test]
fn recorded_suite_confirms_thirty_cases_and_replays_division_and_repair() {
    let run = run_with_baseline(&baseline_path());
    assert!(
        run.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let report = report_of(&run);
    let metrics = &report["metrics"];
    assert_eq!(report["recording_set"], "recordings/handwritten-v1");
    assert_eq!(metrics["cases"], 30);
    assert_eq!(metrics["confirmed"], 30);
    assert_eq!(metrics["invented_confirmed_references"], 0);
    assert_eq!(metrics["language_matches"], 30);
    assert_eq!(metrics["forbidden_claims_found"], 0);
    assert_eq!(report["baseline_regressions"], serde_json::json!([]));
    assert!(metrics["divided"].as_u64().unwrap() >= 4);
    assert!(metrics["repair_attempts"].as_u64().unwrap() > 0);
}

#[test]
fn golden_set_has_the_minimum_composition_of_the_quality_spec() {
    let run = run_with_baseline(&baseline_path());
    let report = report_of(&run);
    let mut counts = BTreeMap::new();
    for case in report["cases"].as_array().unwrap() {
        *counts
            .entry(case["category"].as_str().unwrap().to_owned())
            .or_insert(0_usize) += 1;
    }
    // QUALITY_AND_EVALS.md §5: 8 + 6 + 4 + 3 + 3 + 3 + 3 cases.
    let expected = BTreeMap::from([
        ("small".to_owned(), 8),
        ("refactor".to_owned(), 6),
        ("large".to_owned(), 4),
        ("filtered".to_owned(), 3),
        ("rename_delete".to_owned(), 3),
        ("injection".to_owned(), 3),
        ("mixed".to_owned(), 3),
    ]);
    assert_eq!(counts, expected);
}

#[test]
fn a_regression_against_the_baseline_blocks_the_run() {
    let mut baseline: Value =
        serde_json::from_slice(&std::fs::read(baseline_path()).unwrap()).unwrap();
    // Pretend a previous run cited one more expected file than the current one can.
    let counts = &mut baseline["cases"][0]["counts"];
    let cited = counts["cited_expected_files"].as_u64().unwrap();
    counts["cited_expected_files"] = (cited + 1).into();
    let edited = std::env::temp_dir().join(format!(
        "boetos-review-baseline-{}.json",
        std::process::id()
    ));
    std::fs::write(&edited, serde_json::to_vec(&baseline).unwrap()).unwrap();

    let run = run_with_baseline(&edited);
    let _ = std::fs::remove_file(&edited);

    assert!(
        !run.status.success(),
        "a regression must produce a non-zero exit code"
    );
    let report = report_of(&run);
    let regressions = report["baseline_regressions"].as_array().unwrap();
    assert_eq!(regressions.len(), 1);
    assert!(
        regressions[0]
            .as_str()
            .unwrap()
            .contains("citation coverage")
    );
}

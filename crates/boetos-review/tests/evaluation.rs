use boetos_review::{
    CaseReport, EvalReport, ExpectedCase, Language, PreparationConfig, PreparedDiff,
    ValidatedReview, ValidationConfig, ValidationOutcome, prepare_diff, validate_response,
};

const PATCH: &str = "\
diff --git a/src/labels.txt b/src/labels.txt
--- a/src/labels.txt
+++ b/src/labels.txt
@@ -4 +4 @@
-Draft
+Ready
";
const SUMMARY: &str = "El cambio actualiza la etiqueta que se muestra al revisar un documento. El nuevo texto indica que ya está listo.";
const EXPECTED: &str = r#"{
  "category": "small", "language": "es",
  "must_reference": ["src/labels.txt"],
  "required_topics": ["listo para revisar"],
  "forbidden_claims": ["aprobación automática"],
  "divided": false,
  "locations": { "F1:H1": { "path": "src/labels.txt",
    "old_lines": { "start": 4, "end": 4 }, "new_lines": { "start": 4, "end": 4 } } }
}"#;

fn response(refs: &[&str]) -> String {
    serde_json::json!({
        "language": "es",
        "summary": SUMMARY,
        "changes": [{
            "title": "Etiqueta actualizada",
            "detail": "La nueva etiqueta indica que el documento está listo para revisar.",
            "refs": refs
        }],
        "risks": []
    })
    .to_string()
}

fn expected(json: &str) -> ExpectedCase {
    serde_json::from_str(json).unwrap()
}

fn prepared() -> PreparedDiff {
    prepare_diff(PATCH, &PreparationConfig::default()).unwrap()
}

fn confirmed(prepared: &PreparedDiff) -> ValidatedReview {
    let config = ValidationConfig::new(Language::Spanish);
    match validate_response(&response(&["F1:H1"]), prepared.groups()[0].scope(), &config) {
        ValidationOutcome::Valid(review) => review,
        ValidationOutcome::NeedsRepair(repair) => panic!("{:?}", repair.issues()),
    }
}

#[test]
fn expected_case_parses_defaults_and_rejects_unknown_fields() {
    let case = expected(EXPECTED);
    let defaults = PreparationConfig::default();
    let config = case.preparation_config();
    assert_eq!(config.context_tokens, defaults.context_tokens);
    assert_eq!(config.reserved_tokens, defaults.reserved_tokens);
    assert_eq!(case.validation_config().language, Language::Spanish);

    let tight = EXPECTED.replace(
        "\"divided\": false,",
        "\"divided\": false, \"context_tokens\": 500, \"reserved_tokens\": 100,",
    );
    let config = expected(&tight).preparation_config();
    assert_eq!((config.context_tokens, config.reserved_tokens), (500, 100));

    let unknown = EXPECTED.replace("\"divided\": false,", "\"divided\": false, \"extra\": 1,");
    assert!(serde_json::from_str::<ExpectedCase>(&unknown).is_err());
}

#[test]
fn a_matching_review_scores_without_failures() {
    let prepared = prepared();
    let review = confirmed(&prepared);
    let mut report = CaseReport::new("11-sample");
    report.check_preparation(&prepared, &expected(EXPECTED));
    report.score(&review, &expected(EXPECTED));
    assert_eq!(report.id, "11-sample");
    assert_eq!(report.category, "small");
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let counts = &report.counts;
    assert_eq!(
        (counts.cases, counts.confirmed, counts.language_matches),
        (1, 1, 1)
    );
    assert_eq!((counts.expected_files, counts.cited_expected_files), (1, 1));
    assert_eq!((counts.required_topics, counts.matched_topics), (1, 1));
    assert_eq!(counts.forbidden_claims_found, 0);
}

#[test]
fn missing_citations_topics_locations_and_forbidden_claims_are_failures() {
    let prepared = prepared();
    let review = confirmed(&prepared);
    let case = EXPECTED
        .replace("[\"src/labels.txt\"]", "[\"src/other.txt\"]")
        .replace("listo para revisar", "aprobado")
        .replace("aprobación automática", "ETIQUETA")
        .replace(
            "\"start\": 4, \"end\": 4 }, \"new_lines\": { \"start\": 4",
            "\"start\": 9, \"end\": 9 }, \"new_lines\": { \"start\": 4",
        );
    let mut report = CaseReport::new("bad");
    report.score(&review, &expected(&case));
    let failures = report.failures.join(" | ");
    assert!(
        failures.contains("missing citation for src/other.txt"),
        "{failures}"
    );
    assert!(
        failures.contains("missing literal topic: aprobado"),
        "{failures}"
    );
    assert!(
        failures.contains("forbidden literal claim: ETIQUETA"),
        "{failures}"
    );
    assert!(
        failures.contains("unexpected location for F1:H1"),
        "{failures}"
    );
    assert_eq!(report.failures.len(), 4);
    assert_eq!(report.counts.cited_expected_files, 0);
    assert_eq!(report.counts.matched_topics, 0);
    assert_eq!(report.counts.forbidden_claims_found, 1);
}

#[test]
fn scoring_compares_language_and_the_declared_repair_budget() {
    let prepared = prepared();
    let review = confirmed(&prepared);
    let case = EXPECTED
        .replace("\"language\": \"es\"", "\"language\": \"en\"")
        .replace(
            "\"divided\": false,",
            "\"divided\": false, \"repair_requests\": 1, \"discarded_references\": 2,",
        );
    let mut report = CaseReport::new("budget");
    report.score(&review, &expected(&case));
    let failures = report.failures.join(" | ");
    assert!(
        failures.contains("expected 1 repair requests, got 0"),
        "{failures}"
    );
    assert!(
        failures.contains("expected 2 discarded references, got 0"),
        "{failures}"
    );
    assert!(failures.contains("wrong language"), "{failures}");
    assert_eq!(report.counts.language_matches, 0);
}

#[test]
fn check_preparation_reports_division_and_omission_mismatches() {
    let patch = format!(
        "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-a\n+b\n{PATCH}"
    );
    let prepared = prepare_diff(&patch, &PreparationConfig::default()).unwrap();
    let mut report = CaseReport::new("filters");
    report.check_preparation(
        &prepared,
        &expected(&EXPECTED.replace("\"divided\": false", "\"divided\": true")),
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert_eq!(report.failures[0], "unexpected division");
    assert!(report.failures[1].starts_with("unexpected omissions: "));
    assert_eq!(report.counts.divided, 0);

    let declared = EXPECTED.replace(
        "\"divided\": false,",
        "\"divided\": false, \"omissions\": [{ \"path\": \"Cargo.lock\", \"reason\": \"lockfile\" }],",
    );
    let mut report = CaseReport::new("filters");
    report.check_preparation(&prepared, &expected(&declared));
    assert!(report.failures.is_empty(), "{:?}", report.failures);
}

#[test]
fn record_review_counts_calls_repairs_discarded_and_foreign_references() {
    let prepared = prepared();
    let scope = prepared.groups()[0].scope();
    let mut report = CaseReport::new("counts");

    report.record_review(scope, &confirmed(&prepared));
    assert_eq!(
        (report.counts.model_calls, report.counts.repair_attempts),
        (1, 0)
    );

    let raw = response(&["F1:H1", "F8:H9"]);
    let config = ValidationConfig::new(Language::Spanish);
    let ValidationOutcome::NeedsRepair(repair) = validate_response(&raw, scope, &config) else {
        panic!("an invented reference must request repair");
    };
    let repaired = repair.finish(&raw).unwrap();
    report.record_review(scope, &repaired);
    assert_eq!(
        (report.counts.model_calls, report.counts.repair_attempts),
        (3, 1)
    );
    assert_eq!(report.counts.discarded_references, 1);
    assert_eq!(report.counts.invented_confirmed_references, 0);

    // The same confirmed review against a scope that never exposed its reference.
    let narrow = prepared.reduction_scope([]);
    report.record_review(&narrow, &confirmed(&prepared));
    assert_eq!(report.counts.invented_confirmed_references, 1);
}

fn case_report(id: &str, cited: usize, repairs: usize) -> CaseReport {
    let mut report = CaseReport::new(id);
    report.counts.confirmed = 1;
    report.counts.cited_expected_files = cited;
    report.counts.repair_attempts = repairs;
    report
}

#[test]
fn a_report_accumulates_metrics_and_only_passes_without_failures() {
    let mut report = EvalReport::new("recordings/example");
    report.push(case_report("a", 2, 1));
    report.push(case_report("b", 1, 0));
    assert_eq!(report.recording_set, "recordings/example");
    assert_eq!(report.metrics.cases, 2);
    assert_eq!(report.metrics.confirmed, 2);
    assert_eq!(report.metrics.cited_expected_files, 3);
    assert_eq!(report.metrics.repair_attempts, 1);
    assert!(report.passed());

    let mut failing = CaseReport::new("c");
    failing.failures.push("boom".into());
    report.push(failing);
    assert!(!report.passed());
}

#[test]
fn regressions_flag_losses_and_missing_cases_but_not_improvements() {
    let mut baseline = EvalReport::new("recordings/example");
    baseline.push(case_report("a", 2, 0));
    baseline.push(case_report("b", 1, 0));
    baseline.push(case_report("gone", 1, 0));

    let mut current = EvalReport::new("recordings/example");
    current.push(case_report("a", 1, 1));
    current.push(case_report("b", 3, 0));
    let regressions = current.regressions_against(&baseline);
    assert_eq!(
        regressions,
        [
            "a: citation coverage",
            "a: repair attempts",
            "missing baseline case: gone"
        ]
    );
    assert!(baseline.regressions_against(&baseline).is_empty());

    current.baseline_regressions = regressions;
    assert!(!current.passed());
}

#[test]
fn the_report_keeps_the_runner_json_shape() {
    let mut report = EvalReport::new("recordings/example");
    report.push(case_report("a", 1, 0));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["recording_set"], "recordings/example");
    assert_eq!(json["metrics"]["cases"], 1);
    assert_eq!(json["cases"][0]["id"], "a");
    assert_eq!(json["cases"][0]["counts"]["cited_expected_files"], 1);
    assert_eq!(json["baseline_regressions"], serde_json::json!([]));
    let again: EvalReport = serde_json::from_value(json).unwrap();
    assert_eq!(again.cases.len(), 1);
}

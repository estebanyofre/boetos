//! Runner checks. No network and no keys: replay uses the hand-written recordings.

use std::{path::PathBuf, process::Command, sync::Arc};

use boetos_provider::{
    JudgeProvider, RecordedJudge,
    eval::{
        JudgeOrigin, JudgeSetup, Origin, Report, Suite, SuiteOptions, detect_recording_set,
        replay_case_session, replay_judge_setup, run_suite, run_suite_with,
        sample_for_human_review,
    },
};
use serde_json::Value;

fn evals() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../boetos-review/evals")
}

fn judge_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("evals/judge-replay/handwritten-v1.json")
}

async fn replay(baseline: Option<&Report>) -> Report {
    replay_suite(baseline, false).await.report
}

async fn replay_suite(baseline: Option<&Report>, release: bool) -> Suite {
    let evals = evals();
    let set = detect_recording_set(&evals).unwrap();
    let origin = Origin::Replay {
        recording_set: set.clone(),
    };
    let options = SuiteOptions {
        release,
        judge: Some(replay_judge_setup(&judge_fixture()).unwrap()),
    };
    run_suite_with(&evals, &[], origin, baseline, options, |id, expected| {
        replay_case_session(&evals, &set, id, expected)
    })
    .await
    .unwrap()
}

/// A judge that answers the same fixed scores for every case.
fn fixed_judge(model: &str, origin: JudgeOrigin, reply: &str) -> JudgeSetup<'static> {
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

/// One clean case through recorded answers labelled `live`: stands in for a
/// real run without any network, to exercise the release decision itself.
async fn standin_live(release: bool, judge: Option<JudgeSetup<'static>>, case: &str) -> Report {
    let evals = evals();
    let set = detect_recording_set(&evals).unwrap();
    let live = Origin::Live {
        destination: "https://example.invalid".into(),
    };
    let only = [case.to_owned()];
    run_suite_with(
        &evals,
        &only,
        live,
        None,
        SuiteOptions { release, judge },
        |id, expected| replay_case_session(&evals, &set, id, expected),
    )
    .await
    .unwrap()
    .report
}

#[tokio::test]
async fn replay_scores_the_golden_set_and_never_authorizes_a_release() {
    let report = replay(None).await;
    assert!(report.metrics.counts.cases >= 10);
    assert_eq!(report.metrics.counts.invented_confirmed_references, 0);
    assert_eq!(report.origin.kind, "replay");
    assert_eq!(report.origin.answers_from, "handwritten_recording");
    assert!(!report.verdict.release_authorized);
    // The judge runs from hand-written replies: it proves the path, not any model.
    assert_eq!(report.metrics.quality_judge.status, "replayed_handwritten");
    assert_eq!(
        report.metrics.quality_judge.answers_from.as_deref(),
        Some("handwritten_recording")
    );
    assert!(
        report
            .notes
            .iter()
            .any(|note| note.contains("NOT a real-model"))
    );
    assert!(
        report
            .verdict
            .release_blockers
            .iter()
            .any(|blocker| blocker.starts_with("quality_judge_is_handwritten"))
    );
    // Replay has no timing: it must not fabricate latencies.
    assert_eq!(report.metrics.first_token_latency.samples, 0);
}

#[tokio::test]
async fn replay_confirms_every_case_including_divided_ones() {
    let report = replay(None).await;
    let failed: Vec<_> = report
        .cases
        .iter()
        .filter(|case| !case.case.failures.is_empty())
        .map(|case| (&case.case.id, &case.case.failures))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(report.verdict.run_passes);
}

#[tokio::test]
async fn a_regression_against_the_baseline_blocks_the_run() {
    let mut baseline = replay(None).await;
    // Pretend an earlier run covered more files than this one can.
    baseline.metrics.expected_file_coverage = Some(1.1);
    let report = replay(Some(&baseline)).await;
    assert_eq!(report.baseline.status, "compared");
    assert!(!report.verdict.run_passes);
}

#[tokio::test]
async fn a_replay_baseline_cannot_stand_in_for_a_live_run() {
    let baseline = replay(None).await;
    let evals = evals();
    let set = detect_recording_set(&evals).unwrap();
    let live = Origin::Live {
        destination: "https://example.invalid".into(),
    };
    let only = ["01-review-label".to_owned()];
    let report = run_suite(&evals, &only, live, Some(&baseline), |id, expected| {
        replay_case_session(&evals, &set, id, expected)
    })
    .await
    .unwrap();
    assert_eq!(report.baseline.status, "incomparable");
    assert!(!report.verdict.run_passes);
}

#[test]
fn nothing_runs_without_explicit_consent_even_with_a_key_present() {
    let run = Command::new(env!("CARGO_BIN_EXE_real-evals"))
        .env("BOETOS_EVAL_API_KEY", "not-a-real-key")
        .args(["--model", "m", "--context-window", "128000"])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(run.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&run.stderr).contains("not-a-real-key"));
}

#[test]
fn consent_without_a_key_stops_before_any_call() {
    let run = Command::new(env!("CARGO_BIN_EXE_real-evals"))
        .env_remove("BOETOS_EVAL_API_KEY")
        .args([
            "--i-accept-billing",
            "--model",
            "m",
            "--context-window",
            "128000",
        ])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&run.stderr).contains("BOETOS_EVAL_API_KEY"));
}

#[test]
fn replay_binary_prints_a_report_labelled_as_handwritten() {
    let run = Command::new(env!("CARGO_BIN_EXE_real-evals"))
        .arg("--replay")
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["origin"]["answers_from"], "handwritten_recording");
    assert_eq!(report["verdict"]["release_authorized"], false);
}

#[tokio::test]
async fn the_replayed_judge_scores_every_case_and_reports_the_rubric_decision() {
    let report = replay(None).await;
    let judge = &report.metrics.quality_judge;
    assert_eq!(judge.prompt_version.as_deref(), Some("judge@1.0.0"));
    assert_eq!(judge.judged_cases, report.metrics.counts.cases);
    assert_eq!(judge.unjudged_cases, 0);
    assert_eq!(judge.independent, Some(true));
    assert_eq!(judge.decision.as_deref(), Some("pass"));
    assert!(judge.mean_score.unwrap() >= 4.0 && judge.min_score.unwrap() >= 3);
    assert!(judge.dimensions.accuracy.is_some() && judge.dimensions.conciseness.is_some());
    assert!(report.cases.iter().all(|case| case.judgement.is_some()));
    // Hand-written scores never authorize anything, even if every number passes.
    assert!(!report.verdict.release_authorized);
    assert_eq!(report.verdict.mode, "run");
}

#[tokio::test]
async fn release_mode_makes_every_threshold_block_and_a_replay_can_never_pass_it() {
    let suite = replay_suite(None, true).await;
    let verdict = &suite.report.verdict;
    assert_eq!(verdict.mode, "release");
    assert!(!verdict.run_passes && !verdict.release_authorized);
    assert!(
        verdict
            .blocking_failures
            .iter()
            .any(|item| item.contains("replay of hand-written recordings"))
    );
    // The replay misses the repair-rate threshold: advisory in run mode, blocking here.
    assert!(
        verdict
            .blocking_failures
            .iter()
            .any(|item| item == "release threshold missed: repair_rate")
    );
    assert!(verdict.advisory_failures.is_empty());
}

#[tokio::test]
async fn without_release_mode_only_the_fixed_thresholds_block() {
    let report = replay(None).await;
    assert!(report.verdict.run_passes);
    assert!(
        report
            .verdict
            .advisory_failures
            .iter()
            .any(|item| item.contains("repair_rate"))
    );
}

#[tokio::test]
async fn release_is_authorized_only_with_an_independent_real_judge_and_every_threshold_met() {
    let case = "01-review-label";
    let good = || fixed_judge("judge-model", JudgeOrigin::RealModel, GOOD);

    let report = standin_live(true, Some(good()), case).await;
    assert!(
        report.verdict.release_authorized,
        "{:#?}",
        (&report.verdict, &report.thresholds)
    );
    assert!(report.verdict.run_passes && report.verdict.release_blockers.is_empty());

    // Same recorded answers, but not in release mode: not authorized.
    let report = standin_live(false, Some(good()), case).await;
    assert!(report.verdict.run_passes && !report.verdict.release_authorized);
    assert!(
        report
            .verdict
            .release_blockers
            .iter()
            .any(|item| item.starts_with("not_run_in_release_mode"))
    );

    // No judge: nothing to authorize with.
    let report = standin_live(true, None, case).await;
    assert!(!report.verdict.release_authorized && !report.verdict.run_passes);
    assert_eq!(report.metrics.quality_judge.status, "not_integrated");
    assert!(
        report
            .verdict
            .release_blockers
            .iter()
            .any(|item| item.starts_with("quality_judge_not_integrated"))
    );

    // Judge and evaluated model coincide: marked not independent, release blocked.
    let same = fixed_judge("handwritten-recording", JudgeOrigin::RealModel, GOOD);
    let report = standin_live(true, Some(same), case).await;
    assert_eq!(report.metrics.quality_judge.independent, Some(false));
    assert!(!report.verdict.release_authorized && !report.verdict.run_passes);
    assert!(
        report
            .verdict
            .blocking_failures
            .contains(&"release threshold missed: quality_judge_independent".to_owned())
    );
}

#[tokio::test]
async fn a_score_under_three_or_a_low_mean_fails_the_rubric_and_a_judge_error_leaves_it_incomplete()
{
    let case = "01-review-label";
    let weak = fixed_judge("judge-model", JudgeOrigin::RealModel, WEAK);
    let report = standin_live(true, Some(weak), case).await;
    assert_eq!(
        report.metrics.quality_judge.decision.as_deref(),
        Some("fail")
    );
    assert_eq!(report.metrics.quality_judge.min_score, Some(2));
    assert!(!report.verdict.release_authorized && !report.verdict.run_passes);

    let low_mean = r#"{"accuracy":3,"usefulness":4,"conciseness":4,"rationale":"meh"}"#;
    let report = standin_live(
        true,
        Some(fixed_judge("judge-model", JudgeOrigin::RealModel, low_mean)),
        case,
    )
    .await;
    assert_eq!(report.metrics.quality_judge.min_score, Some(3));
    assert!(report.metrics.quality_judge.mean_score.unwrap() < 4.0);
    assert_eq!(
        report.metrics.quality_judge.decision.as_deref(),
        Some("fail")
    );

    let broken = fixed_judge("judge-model", JudgeOrigin::RealModel, "not json");
    let report = standin_live(true, Some(broken), case).await;
    assert_eq!(
        report.metrics.quality_judge.decision.as_deref(),
        Some("incomplete")
    );
    assert_eq!(
        report.cases[0].judge_error.as_deref(),
        Some("invalid_output")
    );
    assert!(report.cases[0].judgement.is_none());
    assert!(!report.verdict.release_authorized);
    // Without consent to a judge the scores simply do not exist; none are invented.
    assert!(report.metrics.quality_judge.mean_score.is_none());
}

#[tokio::test]
async fn the_human_sample_holds_diff_response_and_scores_and_always_includes_low_scores() {
    let suite = replay_suite(None, false).await;
    let sample = sample_for_human_review(&suite, 4);
    let items = sample["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    for item in items {
        assert!(item["diff"].as_str().unwrap().contains("F1:H1"));
        assert!(item["response"].as_str().unwrap().contains("summary"));
        assert!(item["judge"]["accuracy"].is_u64());
        assert!(item["human"]["accuracy"].is_null());
    }
    assert_eq!(sample["judge"]["answers_from"], "handwritten_recording");

    let weak = fixed_judge("judge-model", JudgeOrigin::RealModel, WEAK);
    let evals = evals();
    let set = detect_recording_set(&evals).unwrap();
    let only = ["01-review-label".to_owned(), "02-sort-order".to_owned()];
    let live = Origin::Live {
        destination: "https://example.invalid".into(),
    };
    let suite = run_suite_with(
        &evals,
        &only,
        live,
        None,
        SuiteOptions {
            release: false,
            judge: Some(weak),
        },
        |id, expected| replay_case_session(&evals, &set, id, expected),
    )
    .await
    .unwrap();
    // Size 0 still exports every case scoring under 3.
    assert_eq!(
        sample_for_human_review(&suite, 0)["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_real-evals"));
    command.env_remove("BOETOS_EVAL_API_KEY");
    command
}

#[test]
fn judge_and_release_flags_are_checked_before_any_key_or_call() {
    for (args, needle) in [
        (vec!["--replay", "--release"], "never authorize"),
        (vec!["--replay", "--judge-model", "j"], "live runs"),
        (
            vec![
                "--i-accept-billing",
                "--model",
                "m",
                "--context-window",
                "9000",
                "--release",
            ],
            "--judge-model",
        ),
        (
            vec![
                "--i-accept-billing",
                "--model",
                "m",
                "--context-window",
                "9000",
                "--export-sample",
                "x.json",
            ],
            "--judge-model",
        ),
    ] {
        let run = bin().args(&args).output().unwrap();
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&run.stderr).contains(needle),
            "{args:?}"
        );
    }
}

#[test]
fn a_judge_needs_consent_and_a_key_like_the_evaluation() {
    let run = bin()
        .args([
            "--judge-model",
            "j",
            "--model",
            "m",
            "--context-window",
            "9000",
        ])
        .env("BOETOS_EVAL_API_KEY", "not-a-real-key")
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(run.stdout.is_empty());

    let run = bin()
        .args([
            "--i-accept-billing",
            "--model",
            "m",
            "--judge-model",
            "j",
            "--context-window",
            "9000",
        ])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&run.stderr).contains("BOETOS_EVAL_API_KEY"));
}

#[test]
fn replay_exports_a_local_sample_and_refuses_to_overwrite_it() {
    let path = std::env::temp_dir().join(format!("boetos-sample-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let run = bin()
        .args(["--replay", "--sample-size", "3", "--export-sample"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0));
    let sample: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(sample["items"].as_array().unwrap().len(), 3);
    let again = bin()
        .args(["--replay", "--export-sample"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(2));
    assert!(again.stdout.is_empty());
    std::fs::remove_file(&path).unwrap();
}

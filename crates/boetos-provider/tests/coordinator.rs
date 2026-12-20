use std::{fmt::Write, sync::Arc};

use boetos_provider::{
    AgentCall, AgentExecutor, CallKind, CancellationToken, PROMPT_VERSION, ProviderError,
    RecordedProvider, RecordingStep, ReviewConfig, ReviewCoordinator, ReviewDraft, ReviewError,
    ReviewEvent,
};
use boetos_review::{Language, OmissionReason};
use serde_json::{Value, json};

fn patch() -> String {
    let mut patch = String::new();
    for name in ["first.txt", "second.txt"] {
        writeln!(
            patch,
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+{}",
            "new ".repeat(550)
        )
        .unwrap();
        if name == "first.txt" {
            patch.push_str("@@ -3 +3 @@\n-before\n+after\n");
        }
    }
    patch.push_str(LOCKFILE);
    patch
}

const LOCKFILE: &str = "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n";

/// A test grant covering the first group only; every dispatch must ask again.
struct FirstGroupOnly(std::sync::Mutex<Vec<usize>>);

#[async_trait::async_trait]
impl AgentExecutor for FirstGroupOnly {
    async fn execute(
        &self,
        call: AgentCall<'_>,
        parent: &CancellationToken,
        emit: &mut (dyn for<'s> FnMut(&'s str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        self.0.lock().unwrap().push(call.index());
        if call.index() != 0 {
            return Err(ProviderError::ContentRejected);
        }
        assert!(call.group().scope().resolve("F1:H1").is_some());
        assert!(call.group().scope().resolve("F2:H1").is_none());
        call.send(&parent.child_token(), emit).await
    }
}

#[tokio::test]
async fn repair_rechecks_the_same_grant_and_denial_stops_consolidation() {
    let coordinator = coordinator(vec![
        step("group", "not-json"),
        step("group_repair", &response(&["F1:H1"]).to_string()),
    ]);
    let plan = coordinator.prepare(&patch()).unwrap();
    let agent = FirstGroupOnly(Default::default());
    let mut verified = vec![];
    let result = plan
        .run_supervised(&CancellationToken::new(), &agent, |event| {
            if let ReviewEvent::Verifying(metrics) = event {
                verified.push(metrics.call);
            }
        })
        .await;
    assert!(matches!(
        result,
        Err(ReviewError::Provider(ProviderError::ContentRejected))
    ));
    assert_eq!(*agent.0.lock().unwrap(), [0, 0, 1]);
    assert_eq!(
        verified,
        [
            CallKind::Group {
                index: 0,
                repair: false
            },
            CallKind::Group {
                index: 0,
                repair: true
            },
        ]
    );
}
const SUMMARY: &str = "The change updates the label shown to readers. It keeps the existing format for the surrounding text.";

fn response(refs: &[&str]) -> Value {
    json!({
        "language": "en",
        "summary": SUMMARY,
        "changes": [{
            "title": "Update the label",
            "detail": "The revised text is displayed in the same position.",
            "refs": refs
        }],
        "risks": []
    })
}

fn step(turn: &str, output: &str) -> Value {
    json!({
        "turn": turn,
        "reply": {
            "fragments": [output],
            "usage": { "input_tokens": 100, "output_tokens": 25 }
        }
    })
}

fn coordinator(script: Vec<Value>) -> ReviewCoordinator {
    let steps: Vec<RecordingStep> = serde_json::from_value(Value::Array(script)).unwrap();
    let provider =
        RecordedProvider::from_sequence("recorded-test", 10_000, PROMPT_VERSION, steps).unwrap();
    ReviewCoordinator::new(Arc::new(provider), ReviewConfig::new(Language::English))
}

#[tokio::test]
async fn consolidates_validated_groups_and_keeps_omissions_and_local_locations() {
    let coordinator = coordinator(vec![
        step("group", &response(&["F1:H1"]).to_string()),
        step("group", &response(&["F2:H1"]).to_string()),
        // F1:H2 was present in a group but was not carried into the consolidation scope.
        step(
            "consolidation",
            &response(&["F1:H1", "F1:H2", "F2:H1"]).to_string(),
        ),
        step(
            "consolidation_repair",
            &response(&["F1:H1", "F1:H2", "F2:H1"]).to_string(),
        ),
    ]);
    let plan = coordinator.prepare(&patch()).unwrap();
    assert_eq!(plan.prepared().groups().len(), 2);
    assert!(
        plan.prepared().groups()[0]
            .scope()
            .resolve("F1:H2")
            .is_some()
    );
    assert!(!plan.prepared().groups()[0].input().contains("Cargo.lock"));
    let mut sent = Vec::new();
    let reviewed = plan
        .run(&CancellationToken::new(), |event| {
            if let ReviewEvent::Sending(call) = event {
                sent.push(call);
            }
        })
        .await
        .unwrap();
    assert_eq!(reviewed.groups.len(), 2);
    assert_eq!(
        sent,
        [
            CallKind::Group {
                index: 0,
                repair: false
            },
            CallKind::Group {
                index: 1,
                repair: false
            },
            CallKind::Consolidation { repair: false },
            CallKind::Consolidation { repair: true },
        ]
    );
    let overview = reviewed.consolidated.unwrap();
    assert_eq!(overview.output().changes[0].refs, ["F1:H1", "F2:H1"]);
    assert_eq!(overview.references()["F2:H1"].path, "second.txt");
    assert_eq!(overview.references()["F2:H1"].new_lines, Some(1..=1));
    assert!(overview.report().repair_used);
    assert_eq!(reviewed.omissions[0].reason, OmissionReason::Lockfile);
    assert_eq!(reviewed.calls[3].usage.unwrap().output_tokens, 25);
}

#[tokio::test]
async fn spends_only_one_repair_across_all_groups() {
    let coordinator = coordinator(vec![
        step("group", "{malformed"),
        step("group_repair", &response(&["F1:H1"]).to_string()),
        step("group", &response(&["F1:H1"]).to_string()),
    ]);
    let plan = coordinator.prepare(&patch()).unwrap();
    let error = plan
        .run(&CancellationToken::new(), |_| {})
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ReviewError::InvalidOutput {
            call: CallKind::Group { index: 1, repair: false },
            issues,
        } if issues.iter().any(|issue| issue.contains("unknown_reference"))
    ));
}

#[tokio::test]
async fn retains_all_groups_when_overview_would_exceed_context() {
    let long_response = |reference| {
        let mut output = response(&[reference]);
        output["summary"] = json!(format!("{SUMMARY} ").repeat(45));
        output.to_string()
    };
    let coordinator = coordinator(vec![
        step("group", &long_response("F1:H1")),
        step("group", &long_response("F2:H1")),
    ]);
    let plan = coordinator.prepare(&patch()).unwrap();
    let reviewed = plan.run(&CancellationToken::new(), |_| {}).await.unwrap();
    assert!(reviewed.consolidation_over_budget);
    assert!(reviewed.consolidated.is_none());
    assert_eq!(reviewed.calls.len(), 2);
    assert_eq!(reviewed.groups[1].references()["F2:H1"].path, "second.txt");
    assert_eq!(reviewed.omissions[0].path, "Cargo.lock");
}

#[tokio::test]
async fn filtered_selection_returns_omissions_without_calling_provider() {
    let coordinator = coordinator(vec![]);
    let plan = coordinator.prepare(LOCKFILE).unwrap();
    let reviewed = plan
        .run(&CancellationToken::new(), |_| {
            panic!("provider call for excluded input")
        })
        .await
        .unwrap();
    assert!(reviewed.groups.is_empty());
    assert_eq!(reviewed.omissions[0].path, "Cargo.lock");
}

#[tokio::test]
async fn includes_truncation_and_validates_the_reference_to_visible_lines() {
    let patch = format!(
        "diff --git a/log.txt b/log.txt\n--- a/log.txt\n+++ b/log.txt\n@@ -0,0 +1,500 @@\n{}",
        "+A sample log line\n".repeat(500)
    );
    let coordinator = coordinator(vec![step("group", &response(&["F1:H1"]).to_string())]);
    let plan = coordinator.prepare(&patch).unwrap();
    let reviewed = plan.run(&CancellationToken::new(), |_| {}).await.unwrap();
    let source = &reviewed.groups[0].references()["F1:H1"];
    assert!(source.truncated);
    assert!(source.new_lines.as_ref().unwrap().end() < &500);
    assert_eq!(reviewed.omissions[0].reason, OmissionReason::HunkTruncated);
    assert_eq!(reviewed.omissions[0].reference.as_deref(), Some("F1:H1"));
}

#[tokio::test]
async fn cancellation_while_streaming_prevents_verification_and_more_calls() {
    let coordinator = coordinator(vec![step("group", &response(&["F1:H1"]).to_string())]);
    let plan = coordinator.prepare(&patch()).unwrap();
    let cancel = CancellationToken::new();
    let mut sent = 0;
    let error = plan
        .run(&cancel, |event| match event {
            ReviewEvent::Sending(_) => sent += 1,
            ReviewEvent::Fragment { .. } => cancel.cancel(),
            ReviewEvent::Verifying(_) => panic!("late verification"),
        })
        .await
        .unwrap_err();
    assert_eq!(sent, 1);
    assert!(matches!(
        error,
        ReviewError::Provider(ProviderError::Cancelled)
    ));
}

#[tokio::test]
async fn a_window_too_small_for_the_prompt_fails_in_prepare_before_any_call() {
    let provider =
        RecordedProvider::from_sequence("tiny", 500, PROMPT_VERSION, Vec::new()).unwrap();
    let coordinator =
        ReviewCoordinator::new(Arc::new(provider), ReviewConfig::new(Language::English));
    let error = coordinator.prepare(&patch()).err().unwrap();
    assert_eq!(error, boetos_review::PreparationError::InvalidBudget);
}

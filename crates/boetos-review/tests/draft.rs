use std::{fs, path::Path};

use boetos_review::project_draft;
use serde_json::Value;

/// Every byte prefix of every recorded response projects without panicking,
/// only ever grows, and the complete response gives exactly its text fields.
#[test]
fn recorded_responses_project_consistently_at_every_byte() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/recordings/handwritten-v1");
    let mut responses = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let recording: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let calls = recording["groups"]
            .as_array()
            .unwrap()
            .iter()
            .chain(recording.get("reduction"));
        for response in calls.filter_map(|call| call["first"].as_object()) {
            let raw = serde_json::to_string(response).unwrap();
            let complete = project_draft(raw.as_bytes());
            assert_eq!(complete.summary.as_deref(), response["summary"].as_str());
            let changes = response["changes"].as_array().unwrap();
            assert_eq!(complete.changes.len(), changes.len());
            for (shown, source) in complete.changes.iter().zip(changes) {
                assert_eq!(shown.title.as_deref(), source["title"].as_str());
                assert_eq!(shown.detail.as_deref(), source["detail"].as_str());
            }
            // serde_json orders keys alphabetically, so fields arrive in any order.
            let mut previous_changes = 0;
            for end in 0..=raw.len() {
                let partial = project_draft(&raw.as_bytes()[..end]);
                if let Some(summary) = &partial.summary {
                    assert!(
                        complete
                            .summary
                            .as_ref()
                            .unwrap()
                            .starts_with(summary.as_str())
                    );
                }
                assert!(
                    partial.changes.len() >= previous_changes,
                    "changes shrank at {end}"
                );
                previous_changes = partial.changes.len();
                for (shown, done) in partial.changes.iter().zip(&complete.changes) {
                    for (shown, done) in
                        [(&shown.title, &done.title), (&shown.detail, &done.detail)]
                    {
                        if let Some(shown) = shown {
                            assert!(
                                done.as_ref().unwrap().starts_with(shown.as_str()),
                                "prefix {end} of {raw}"
                            );
                        }
                    }
                }
            }
            responses += 1;
        }
    }
    assert!(responses >= 30, "only {responses} responses projected");
}

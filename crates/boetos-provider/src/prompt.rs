use serde_json::{Value, json};

use crate::{ReviewInput, ReviewTurn};

/// Version of the defensive review instructions, repair data format, and output schema.
pub const PROMPT_VERSION: &str = "diff_summary@1.1.0";

pub(crate) const SYSTEM: &str = include_str!("../prompts/diff_summary@1.1.0.txt");
pub(crate) const SCHEMA: &str = boetos_review::REVIEW_SCHEMA;

pub(crate) fn messages(input: ReviewInput<'_>) -> Value {
    json!([
        { "role": "system", "content": SYSTEM },
        { "role": "user", "content": user_message(input) },
    ])
}

pub(crate) fn user_message(input: ReviewInput<'_>) -> String {
    let (diff, partials, repair) = match input.turn {
        ReviewTurn::Initial => (Some(input.prepared_diff), None, None),
        ReviewTurn::Repair {
            previous_draft,
            diagnostics,
        } => (
            Some(input.prepared_diff),
            None,
            Some((previous_draft, diagnostics)),
        ),
        ReviewTurn::Consolidate { partials } => (None, Some(partials), None),
        ReviewTurn::RepairConsolidation {
            partials,
            previous_draft,
            diagnostics,
        } => (None, Some(partials), Some((previous_draft, diagnostics))),
    };
    let mut data = json!({ "language": input.language });
    if let Some(diff) = diff {
        data["prepared_diff"] = json!(diff);
    }
    if let Some(partials) = partials {
        data["partial_reviews"] = json!(partials);
    }
    if let Some((previous_draft, diagnostics)) = repair {
        data["repair"] = json!({ "previous_draft": previous_draft, "diagnostics": diagnostics });
    }
    frame("review_data", &data)
}

/// Data frame shared by every prompt: the payload travels as one JSON value inside a tag.
/// JSON quoting preserves the complete text; escaping angle brackets prevents any field
/// value from spelling the outer delimiter literally.
pub(crate) fn frame(tag: &str, data: &Value) -> String {
    let framed = data
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    format!("<{tag}>\n{framed}\n</{tag}>")
}

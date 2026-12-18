use boetos_review::{
    Language, PreparationConfig, ValidationConfig, ValidationIssue, ValidationOutcome,
    ValidationWarning, prepare_diff, validate_response,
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

fn response(summary: &str, language: &str, refs: &[&str]) -> String {
    serde_json::json!({
        "language": language,
        "summary": summary,
        "changes": [{
            "title": "Etiqueta actualizada",
            "detail": "La nueva etiqueta indica que el documento está listo para revisar.",
            "refs": refs
        }],
        "risks": []
    })
    .to_string()
}

#[test]
fn repairs_once_then_discards_only_references_that_still_cannot_be_verified() {
    let prepared = prepare_diff(PATCH, &PreparationConfig::default()).unwrap();
    let scope = prepared.groups()[0].scope();
    let raw = response(SUMMARY, "es", &["F1:H1", "F8:H9"]);
    let ValidationOutcome::NeedsRepair(repair) =
        validate_response(&raw, scope, &ValidationConfig::new(Language::Spanish))
    else {
        panic!("an invented reference must request repair");
    };
    assert!(matches!(
        repair.issues(),
        [ValidationIssue::UnknownReference { id, .. }] if id == "F8:H9"
    ));

    let review = repair.finish(&raw).unwrap();
    assert_eq!(review.output().changes[0].refs, ["F1:H1"]);
    assert_eq!(review.references()["F1:H1"].new_lines, Some(4..=4));
    assert_eq!(
        review.report().warnings,
        [ValidationWarning::DiscardedReference {
            field: "changes[0]".into(),
            id: "F8:H9".into()
        }]
    );
    assert!(review.report().repair_used);
}

#[test]
fn a_repaired_risk_without_any_valid_reference_cannot_be_confirmed() {
    let prepared = prepare_diff(PATCH, &PreparationConfig::default()).unwrap();
    let scope = prepared.groups()[0].scope();
    let mut raw: serde_json::Value =
        serde_json::from_str(&response(SUMMARY, "es", &["F1:H1"])).unwrap();
    raw["risks"] = serde_json::json!([{
        "detail": "Conviene comprobar que la etiqueta se lea bien en la lista.",
        "refs": ["F1:H99"]
    }]);
    let raw = raw.to_string();
    let ValidationOutcome::NeedsRepair(repair) =
        validate_response(&raw, scope, &ValidationConfig::new(Language::Spanish))
    else {
        panic!("risk refers to missing evidence");
    };
    let failure = repair.finish(&raw).unwrap_err();
    assert_eq!(failure.to_string(), "invalid_output");
    assert!(
        failure
            .issues
            .contains(&ValidationIssue::MissingReferences {
                field: "risks[0]".into()
            })
    );
}

#[test]
fn a_reduction_cannot_cite_a_hunk_omitted_from_its_partial_summaries() {
    let prepared = prepare_diff(PATCH, &PreparationConfig::default()).unwrap();
    let scope = prepared.reduction_scope(["F8:H8"]);
    let raw = response(SUMMARY, "es", &["F1:H1"]);
    assert!(matches!(
        validate_response(&raw, &scope, &ValidationConfig::new(Language::Spanish)),
        ValidationOutcome::NeedsRepair(_)
    ));
}

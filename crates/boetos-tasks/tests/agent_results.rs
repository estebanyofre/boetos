//! Resultado estructurado `agent_result@1.0.0` (TK #148): esquema, fuentes y golden sets.

use boetos_tasks::*;
use serde_json::Value;

fn sources(ids: &[String]) -> Vec<Source> {
    ids.iter()
        .map(|id| Source {
            id: id.clone(),
            label: format!("lectura {id}"),
        })
        .collect()
}

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    #[serde(default)]
    sources: Vec<String>,
    /// Respuestas grabadas: la primera y, si hubo, la reparación.
    replies: Vec<String>,
    /// `valid`, `repaired` o `invalid`.
    expected: String,
}

/// Lo mismo que hace el orquestador: validar y admitir una sola reparación.
fn run(case: &Case) -> (&'static str, Option<ValidatedResult>) {
    let known = sources(&case.sources);
    for (attempt, reply) in case.replies.iter().take(2).enumerate() {
        if let Ok(result) = validate_result(reply, &known) {
            let how = if attempt == 0 { "valid" } else { "repaired" };
            return (how, Some(result));
        }
    }
    ("invalid", None)
}

#[test]
fn golden_sets_cover_every_enabled_task() {
    let schema: Value = serde_json::from_str(RESULT_SCHEMA_JSON).unwrap();
    for task in ResultTask::ALL {
        let path = format!(
            "{}/evals/agent_results/{}.json",
            env!("CARGO_MANIFEST_DIR"),
            task.as_str()
        );
        let cases: Vec<Case> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(cases.len() >= 6, "{}", task.as_str());
        for case in &cases {
            let (outcome, result) = run(case);
            assert_eq!(outcome, case.expected, "{}: {}", task.as_str(), case.name);
            let Some(result) = result else { continue };
            // Cero referencias inventadas en lo aceptado.
            for id in result.claims.iter().flat_map(|c| &c.sources) {
                assert!(case.sources.contains(id), "{}: {id}", case.name);
            }
            // Conformidad con el esquema publicado.
            let value = serde_json::json!({ "summary": result.summary, "claims": result.claims });
            conforms(&schema, &value, &case.name);
        }
    }
}

/// Lo que el esquema publicado declara, comprobado sobre un valor aceptado.
fn conforms(schema: &Value, value: &Value, case: &str) {
    match schema["type"].as_str().unwrap() {
        "object" => {
            let object = value.as_object().unwrap();
            let properties = schema["properties"].as_object().unwrap();
            for key in object.keys() {
                assert!(properties.contains_key(key), "{case}: sobra {key}");
            }
            for key in schema["required"].as_array().unwrap() {
                let key = key.as_str().unwrap();
                conforms(&properties[key], &object[key], case);
            }
        }
        "array" => {
            let array = value.as_array().unwrap();
            let count = array.len() as u64;
            assert!(count >= schema["minItems"].as_u64().unwrap_or(0), "{case}");
            assert!(
                count <= schema["maxItems"].as_u64().unwrap_or(u64::MAX),
                "{case}"
            );
            for item in array {
                conforms(&schema["items"], item, case);
            }
        }
        _ => {
            let length = value.as_str().unwrap().chars().count() as u64;
            assert!(
                length >= schema["minLength"].as_u64().unwrap_or(0),
                "{case}"
            );
            assert!(
                length <= schema["maxLength"].as_u64().unwrap_or(u64::MAX),
                "{case}"
            );
        }
    }
}

#[test]
fn only_cited_sources_are_listed_and_unsourced_claims_say_so() {
    let known = sources(&["S1".into(), "S2".into()]);
    let result = validate_result(
        r#"{"summary":"Hay dos.","claims":[{"text":"Uno","sources":["S2"]},{"text":"Dos","sources":[]}]}"#,
        &known,
    )
    .unwrap();
    assert_eq!(result.sources, [known[1].clone()]);
    assert_eq!(
        result.render(),
        "Hay dos.\n\n- Uno [S2]\n- Dos [sin fuente]\n\nFuentes:\n- S2: lectura S2"
    );
    let report: Value =
        serde_json::from_str(&validation_report(ResultTask::Research, None, Ok(&result))).unwrap();
    assert_eq!(report["schema"], RESULT_SCHEMA);
    assert_eq!(report["valid"], true);
    assert_eq!(report["repaired"], false);
}

#[tokio::test]
async fn the_requirement_and_its_report_are_stored_with_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(dir.path().join("tasks.db"))
        .await
        .unwrap();
    let agent = db
        .ensure_main_agent("Boetos".into(), "x".into(), 100)
        .await
        .unwrap();
    let authority = RunAuthority {
        conversation_id: None,
        approval: ApprovalLevel::Automatic,
    };
    let run = db
        .create_run(
            agent.id,
            None,
            RunSource::Delegate,
            "x".into(),
            authority,
            100,
        )
        .await
        .unwrap();
    assert_eq!(db.run_result(run.id.clone()).await.unwrap(), None);
    db.require_result(run.id.clone(), ResultTask::Research)
        .await
        .unwrap();
    db.set_result_report(run.id.clone(), "{}".into())
        .await
        .unwrap();
    assert_eq!(
        db.run_result(run.id).await.unwrap(),
        Some((ResultTask::Research, Some("{}".into())))
    );
}

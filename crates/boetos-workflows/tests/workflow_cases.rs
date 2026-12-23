//! Casos grabados del flujo del agente (TK #56): pedido en lenguaje llano →
//! definición de workflow válida, con su riesgo esperado. Se carga
//! `evals/workflow-cases.json` y cada definición se valida contra el catálogo.
//! No miden cuánto acierta un modelo: eso es la evaluación manual con proveedor
//! real (Docs/QUALITY_AND_EVALS.md). Fijan que el destino sigue siendo alcanzable.

use boetos_workflows::{Catalog, Risk, Workflow, summarize::summarize, validate::validate};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    #[allow(dead_code)]
    pedido: String,
    riesgo_esperado: Risk,
    definition: Workflow,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../evals/workflow-cases.json")).expect("fixtures legibles")
}

#[test]
fn every_recorded_case_is_a_valid_workflow_with_the_expected_risk() {
    let catalog = Catalog::builtin();
    let fixture = fixture();
    assert!(!fixture.cases.is_empty());
    for case in &fixture.cases {
        let issues = validate(&case.definition, &catalog);
        assert!(
            issues.is_empty(),
            "{} ({}): {issues:#?}",
            case.id,
            case.definition.id
        );
        let summary = summarize(&case.definition, &catalog, false);
        assert_eq!(
            summary.risk, case.riesgo_esperado,
            "{}: riesgo {}",
            case.id, summary.cost
        );
        assert!(
            !summary.triggers.is_empty(),
            "{}: el resumen nombra el disparador",
            case.id
        );
    }
}

#[test]
fn the_cases_cover_poll_schedule_and_agent_triggers() {
    let fixture = fixture();
    let ids: Vec<&str> = fixture
        .cases
        .iter()
        .map(|case| case.definition.triggers[0].kind.as_str())
        .collect();
    assert!(ids.contains(&"trigger.poll"), "{ids:?}");
    assert!(ids.contains(&"trigger.schedule"), "{ids:?}");
    assert!(ids.contains(&"trigger.agent"), "{ids:?}");
}

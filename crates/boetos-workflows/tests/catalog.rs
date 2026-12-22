use std::collections::BTreeSet;

use boetos_workflows::{Catalog, Category, Risk, describe, search};
use serde_json::Value;

fn ids(results: &[boetos_workflows::ComponentSummary]) -> Vec<&str> {
    results.iter().map(|c| c.type_id.as_str()).collect()
}

fn top(query: &str) -> String {
    let catalog = Catalog::builtin();
    search(&catalog, query, None, 8)
        .first()
        .map(|c| c.type_id.clone())
        .unwrap_or_else(|| panic!("«{query}» no encontró nada"))
}

#[test]
fn component_ids_are_unique_and_versioned() {
    let catalog = Catalog::builtin();
    let mut seen = BTreeSet::new();
    for spec in catalog.iter() {
        assert!(spec.version >= 1, "{}", spec.type_id);
        assert!(
            seen.insert((spec.type_id.clone(), spec.version)),
            "repetido: {}",
            spec.type_id
        );
        assert!(
            !spec.title.is_empty() && !spec.description.is_empty(),
            "{}",
            spec.type_id
        );
        assert!(
            !spec.examples.is_empty(),
            "{} no tiene ejemplo",
            spec.type_id
        );
    }
    assert!(catalog.len() >= 35, "{}", catalog.len());
}

#[test]
fn the_llm_model_param_asks_for_the_provider_list() {
    let catalog = Catalog::builtin();
    let spec = catalog
        .iter()
        .find(|spec| spec.type_id == "llm.call")
        .unwrap();
    assert_eq!(
        spec.params_schema["properties"]["model"]["format"],
        "llm-model"
    );
}

#[test]
fn every_params_schema_is_a_valid_json_schema() {
    for spec in Catalog::builtin().iter() {
        jsonschema::meta::validate(&spec.params_schema)
            .unwrap_or_else(|e| panic!("{}: {e}", spec.type_id));
        if !spec.outputs_schema.as_object().is_none_or(|o| o.is_empty()) {
            jsonschema::meta::validate(&spec.outputs_schema)
                .unwrap_or_else(|e| panic!("{} (salida): {e}", spec.type_id));
        }
    }
}

#[test]
fn every_example_validates_against_its_own_schema() {
    for spec in Catalog::builtin().iter() {
        let validator = jsonschema::validator_for(&spec.params_schema).unwrap();
        for example in &spec.examples {
            let errors: Vec<String> = validator
                .iter_errors(example)
                .map(|e| e.to_string())
                .collect();
            assert!(
                errors.is_empty(),
                "{}: {example} → {errors:?}",
                spec.type_id
            );
        }
    }
}

#[test]
fn expression_params_point_at_real_fields() {
    for spec in Catalog::builtin().iter() {
        for path in &spec.expression_params {
            let mut pointer = String::new();
            for part in path.split('.') {
                pointer.push_str(&format!("/properties/{part}"));
            }
            assert!(
                spec.params_schema.pointer(&pointer).is_some(),
                "{}: `{path}` no está en su esquema",
                spec.type_id
            );
        }
    }
}

#[test]
fn examples_that_use_expressions_actually_compile() {
    let expr = boetos_workflows::Expressions::new();
    for spec in Catalog::builtin().iter() {
        for example in &spec.examples {
            for path in &spec.expression_params {
                let mut value = example;
                let mut found = true;
                for part in path.split('.') {
                    match value.get(part) {
                        Some(next) => value = next,
                        None => found = false,
                    }
                    if !found {
                        break;
                    }
                }
                if let (true, Value::String(text)) = (found, value) {
                    expr.check_expression(text)
                        .unwrap_or_else(|e| panic!("{} `{path}`: {e}", spec.type_id));
                }
            }
        }
    }
}

#[test]
fn only_the_documented_components_are_always_visible() {
    let catalog = Catalog::builtin();
    let mut core: Vec<&str> = catalog.core().iter().map(|s| s.type_id.as_str()).collect();
    core.sort_unstable();
    assert_eq!(
        core,
        [
            "flow.if",
            "llm.call",
            "notify.toast",
            "trigger.manual",
            "trigger.poll",
            "trigger.schedule"
        ]
    );
}

#[test]
fn risks_follow_what_a_component_can_do() {
    let catalog = Catalog::builtin();
    let risk = |id: &str| catalog.latest(id).unwrap().risk;
    assert_eq!(risk("flow.if"), Risk::Read);
    assert_eq!(risk("log"), Risk::Read);
    assert_eq!(risk("notify.toast"), Risk::Notify);
    assert_eq!(risk("tts.speak"), Risk::Notify);
    assert_eq!(risk("state.set"), Risk::LocalWrite);
    assert_eq!(risk("llm.call"), Risk::External);
    assert!(Risk::Read < Risk::Notify && Risk::Notify < Risk::LocalWrite);
    assert!(Risk::LocalWrite < Risk::External && Risk::External < Risk::Destructive);
}

#[test]
fn describe_returns_the_latest_or_an_exact_version() {
    let catalog = Catalog::builtin();
    assert_eq!(describe(&catalog, "flow.if").unwrap().version, 1);
    assert_eq!(describe(&catalog, "flow.if@1").unwrap().type_id, "flow.if");
    assert!(describe(&catalog, "flow.if@2").is_none());
    assert!(describe(&catalog, "flow.if@x").is_none());
    assert!(describe(&catalog, "nada").is_none());
}

// --- Búsqueda -----------------------------------------------------------------

#[test]
fn search_finds_the_obvious_component_first() {
    assert_eq!(top("if"), "flow.if");
    assert_eq!(top("condición"), "flow.if");
    assert_eq!(top("condicion"), "flow.if");
    assert_eq!(top("switch"), "flow.switch");
    assert_eq!(top("for each"), "flow.for_each");
    assert_eq!(top("while"), "flow.while");
    assert_eq!(top("esperar"), "flow.wait");
    assert_eq!(top("sub workflow"), "flow.sub_workflow");
    assert_eq!(top("regex"), "text.regex");
}

#[test]
fn search_understands_spanish_inflections_and_accents() {
    assert_eq!(top("notificar"), "notify.toast");
    assert_eq!(top("notificación"), "notify.toast");
    assert_eq!(top("notificaciones"), "notify.toast");
    assert_eq!(top("avisar"), "notify.toast");
    assert_eq!(top("decir en voz alta"), "tts.speak");
    assert_eq!(top("resumir"), "llm.call");
}

#[test]
fn stem_matching_finds_forms_that_no_tag_spells_out() {
    // «notificando», «esperando», «programando» y «validando» no están en
    // ninguna etiqueta: solo salen por compartir raíz con la palabra de la ficha.
    assert_eq!(top("notificando"), "notify.toast");
    assert_eq!(top("esperando"), "flow.wait");
    assert_eq!(top("programando"), "trigger.schedule");
    assert_eq!(top("validando"), "json.validate");
}

#[test]
fn stem_matching_does_not_match_unrelated_words() {
    let catalog = Catalog::builtin();
    // «flood» y «flow» comparten 3 letras: no alcanza como raíz.
    assert!(search(&catalog, "flood", None, 8).is_empty());
    // Tres letras iguales al principio tampoco alcanzan («notaría» y «notify»).
    assert!(search(&catalog, "notaria", None, 8).is_empty());
}

#[test]
fn search_finds_the_mail_use_case() {
    // El caso que originó la serie: revisar el correo y avisar si cambió.
    assert_eq!(top("avisame cuando llegue un correo nuevo"), "trigger.poll");
    assert_eq!(top("revisar cada 10 minutos si cambió"), "trigger.poll");
    assert_eq!(top("detectar cambio"), "trigger.poll");
    let catalog = Catalog::builtin();
    let found = ids(&search(&catalog, "correo nuevo avisar", None, 3)).join(",");
    assert!(
        found.contains("trigger.poll") && found.contains("notify.toast"),
        "{found}"
    );
}

#[test]
fn search_handles_english_too() {
    assert_eq!(top("notify"), "notify.toast");
    assert_eq!(top("polling"), "trigger.poll");
    assert_eq!(top("schedule"), "trigger.schedule");
    assert_eq!(top("loop over a list"), "flow.for_each");
    assert_eq!(top("summarize"), "llm.call");
}

#[test]
fn search_can_be_narrowed_by_category() {
    let catalog = Catalog::builtin();
    let triggers = search(&catalog, "cada", Some(Category::Trigger), 20);
    assert!(!triggers.is_empty());
    assert!(
        triggers.iter().all(|c| c.category == Category::Trigger),
        "{triggers:?}"
    );
    assert!(search(&catalog, "notificar", Some(Category::Ai), 20).is_empty());
}

#[test]
fn search_limit_is_respected_and_clamped() {
    let catalog = Catalog::builtin();
    assert_eq!(search(&catalog, "", None, 3).len(), 3);
    assert_eq!(search(&catalog, "", None, 0).len(), 1);
    assert!(search(&catalog, "", None, 10_000).len() <= 50);
}

#[test]
fn an_empty_query_browses_and_nonsense_finds_nothing() {
    let catalog = Catalog::builtin();
    let browse = search(&catalog, "", Some(Category::Flow), 50);
    assert!(browse.len() >= 10 && browse.iter().all(|c| c.category == Category::Flow));
    assert!(search(&catalog, "zzqxv kjwpq", None, 8).is_empty());
    assert!(
        search(&catalog, "   ", Some(Category::Io), 50)
            .iter()
            .all(|c| c.category == Category::Io)
    );
}

#[test]
fn search_is_deterministic() {
    let catalog = Catalog::builtin();
    for query in ["cada día resumir archivos", "json", "variable", "x"] {
        let first = search(&catalog, query, None, 20);
        let second = search(&catalog, query, None, 20);
        assert_eq!(first, second, "{query}");
    }
}

#[test]
fn stop_words_do_not_dominate() {
    // «de», «la», «el»… no deben acercar componentes que no tratan del tema.
    let catalog = Catalog::builtin();
    let plain = ids(&search(&catalog, "esperar", None, 3)).join(",");
    let wordy = ids(&search(&catalog, "esperar de la el", None, 3)).join(",");
    assert_eq!(plain, wordy);
}

#[test]
fn results_carry_what_the_agent_needs_to_choose() {
    let catalog = Catalog::builtin();
    let hit = &search(&catalog, "llm", None, 1)[0];
    assert_eq!(hit.type_id, "llm.call");
    assert_eq!(hit.risk, Risk::External);
    assert!(hit.core);
    assert!(!hit.description.is_empty());
}

mod common;

use boetos_workflows::{
    Concurrency, ConcurrencyMode, Expressions, SCHEMA, Workflow, expr, is_identifier, split_kind,
};
use common::{parse, valid};
use serde_json::json;

// --- Expresiones -------------------------------------------------------------

fn context() -> serde_json::Value {
    json!({
        "trigger": {"value": 5, "previous": 3},
        "nodes": {"contar": {"output": {"unread": 5, "tags": ["a", "b"]}}},
        "inputs": {"nombre": "Ana"}
    })
}

#[test]
fn templates_render_text() {
    let e = Expressions::new();
    let out = e
        .render(
            "Tenés {{ trigger.value }} sin leer, {{ inputs.nombre }}",
            &context(),
        )
        .unwrap();
    assert_eq!(out, "Tenés 5 sin leer, Ana");
}

#[test]
fn expressions_evaluate_to_json_values() {
    let e = Expressions::new();
    assert_eq!(
        e.eval("trigger.value > trigger.previous", &context())
            .unwrap(),
        json!(true)
    );
    assert_eq!(
        e.eval("trigger.value - trigger.previous", &context())
            .unwrap(),
        json!(2)
    );
    assert_eq!(
        e.eval("nodes.contar.output.tags", &context()).unwrap(),
        json!(["a", "b"])
    );
    assert_eq!(
        e.eval("inputs.nombre | upper", &context()).unwrap(),
        json!("ANA")
    );
}

#[test]
fn undefined_variables_are_errors_not_silent_blanks() {
    let e = Expressions::new();
    // Devuelto tal cual: antes salía `null` y un sondeo no habría disparado nunca.
    let err = e
        .eval("nodes.contar.output.unreadd", &context())
        .unwrap_err();
    assert!(err.0.contains("indefinido"), "{err}");
    // Usado en una operación o en un texto: error del motor.
    assert!(
        e.eval("nodes.contar.output.unreadd + 1", &context())
            .is_err()
    );
    assert!(e.render("{{ nada }}", &context()).is_err());
    // Un campo que existe con valor null sí es válido: no es lo mismo que indefinido.
    assert_eq!(e.eval("x", &json!({"x": null})).unwrap(), json!(null));
}

#[test]
fn runaway_templates_run_out_of_fuel_instead_of_hanging() {
    let e = Expressions::new();
    let started = std::time::Instant::now();
    let result = e.render(
        "{% for i in range(1000000000) %}{{ i }}{% endfor %}",
        &context(),
    );
    assert!(result.is_err(), "no debería terminar");
    assert!(
        started.elapsed().as_secs() < 5,
        "tardó {:?}",
        started.elapsed()
    );
}

#[test]
fn oversized_expressions_are_refused_before_compiling() {
    let e = Expressions::new();
    let huge = "1 + ".repeat(expr::MAX_EXPR_LEN) + "1";
    assert!(e.check_expression(&huge).unwrap_err().0.contains("supera"));
    assert!(e.check_template(&huge).is_err());
}

#[test]
fn check_reports_the_paths_an_expression_reads() {
    let e = Expressions::new();
    let paths = e
        .check_expression("nodes.contar.output.unread > trigger.previous")
        .unwrap();
    assert!(paths.contains("nodes.contar.output.unread"), "{paths:?}");
    assert!(paths.contains("trigger.previous"), "{paths:?}");

    let paths = e
        .check_template("Hola {{ inputs.nombre }} {% if vars.x %}!{% endif %}")
        .unwrap();
    assert!(
        paths.contains("inputs.nombre") && paths.contains("vars.x"),
        "{paths:?}"
    );
}

#[test]
fn syntax_errors_are_caught_without_running_anything() {
    let e = Expressions::new();
    assert!(e.check_expression("a >").is_err());
    assert!(e.check_template("{{ a ").is_err());
    assert!(e.check_template("{% if x %}sin cerrar").is_err());
}

#[test]
fn template_detection_matches_what_the_validator_compiles() {
    assert!(expr::is_template("{{ a }}") && expr::is_template("{% if a %}"));
    assert!(!expr::is_template("texto {llano}") && !expr::is_template("100%"));
}

// --- Modelo ------------------------------------------------------------------

#[test]
fn a_minimal_definition_fills_in_the_defaults() {
    let def: Workflow = serde_json::from_value(json!({
        "schema": SCHEMA, "id": "x", "name": "X",
        "nodes": [{"id": "a", "type": "log", "params": {"message": "m"}}]
    }))
    .unwrap();
    assert_eq!(def.concurrency, Concurrency::default());
    assert_eq!(
        def.concurrency.max, 1,
        "el valor por defecto debe ser válido"
    );
    assert_eq!(def.concurrency.mode, ConcurrencyMode::Single);
    assert!(def.triggers.is_empty() && def.edges.is_empty());
    assert_eq!(def.permissions.llm.max_tokens_per_run, 0);
}

#[test]
fn json_round_trips_without_loss() {
    let def = valid();
    let back: Workflow = serde_json::from_str(&serde_json::to_string(&def).unwrap()).unwrap();
    assert_eq!(def, back);
}

#[test]
fn unknown_top_level_fields_in_enums_are_rejected() {
    let bad = json!({"schema": SCHEMA, "id": "x", "name": "X",
        "concurrency": {"mode": "caotico"}, "nodes": []});
    assert!(serde_json::from_value::<Workflow>(bad).is_err());
}

#[test]
fn the_content_hash_ignores_the_canvas_but_not_the_behavior() {
    let base = valid();
    let mut moved = base.clone();
    moved.ui = json!({"nodes": {"contar": {"x": 10, "y": 20}}});
    assert_eq!(
        base.content_hash(),
        moved.content_hash(),
        "las posiciones no cambian el hash"
    );

    let mut changed = base.clone();
    changed.nodes[2].params = json!({"body": "otro texto"});
    assert_ne!(base.content_hash(), changed.content_hash());

    let mut renamed = base.clone();
    renamed.name = "Otro nombre".into();
    assert_ne!(base.content_hash(), renamed.content_hash());
}

#[test]
fn the_content_hash_ignores_key_order_in_the_source() {
    let a = parse(json!({"schema": SCHEMA, "id": "x", "name": "X",
        "nodes": [{"id": "a", "type": "const", "params": {"value": {"p": 1, "q": 2}}}]}));
    let b = parse(
        json!({"nodes": [{"params": {"value": {"q": 2, "p": 1}}, "type": "const", "id": "a"}],
        "name": "X", "id": "x", "schema": SCHEMA}),
    );
    assert_eq!(a.content_hash(), b.content_hash());
    assert_eq!(a.content_hash().len(), 64);
}

#[test]
fn kinds_split_into_type_and_version() {
    assert_eq!(split_kind("flow.if"), Some(("flow.if", 1)));
    assert_eq!(split_kind("flow.if@3"), Some(("flow.if", 3)));
    for bad in ["", "@2", "flow.if@", "flow.if@0", "flow.if@-1", "flow.if@x"] {
        assert_eq!(split_kind(bad), None, "{bad:?}");
    }
}

#[test]
fn identifiers_are_safe_to_use_inside_expressions() {
    for good in ["a", "_x", "correo_nuevo", "N1", &"a".repeat(64)] {
        assert!(is_identifier(good), "{good}");
    }
    for bad in ["", "1a", "a-b", "a b", "a.b", "ñandú", &"a".repeat(65)] {
        assert!(!is_identifier(bad), "{bad}");
    }
}

mod common;

use std::collections::HashMap;

use boetos_workflows::{Catalog, Workflow, WorkflowLookup, validate, validate_sub_workflows};
use common::{codes, find, parse, tweak, valid};
use serde_json::json;

fn check(def: &Workflow) -> Vec<boetos_workflows::Issue> {
    validate(def, &Catalog::builtin())
}

#[test]
fn the_reference_workflow_is_valid() {
    assert_eq!(check(&valid()), vec![]);
}

#[test]
fn header_problems_are_reported_with_exact_paths() {
    let def = tweak(|v| {
        v["schema"] = json!("otro/v9");
        v["id"] = json!("1-malo");
        v["name"] = json!("   ");
    });
    let issues = check(&def);
    assert_eq!(find(&issues, "schema.unsupported").path, "/schema");
    assert_eq!(find(&issues, "id.invalid").path, "/id");
    assert_eq!(find(&issues, "name.invalid").path, "/name");
}

#[test]
fn every_problem_is_reported_at_once() {
    let def = tweak(|v| {
        v["nodes"][1]["params"] = json!({});
        v["nodes"][2]["type"] = json!("no.existe");
        v["edges"][0]["to"] = json!("fantasma");
    });
    let issues = check(&def);
    let codes = codes(&issues);
    assert!(codes.contains(&"params.invalid"), "{codes:?}");
    assert!(codes.contains(&"node.unknown_type"), "{codes:?}");
    assert!(codes.contains(&"edge.unknown_node"), "{codes:?}");
}

#[test]
fn node_ids_must_be_safe_and_unique() {
    let def = tweak(|v| {
        v["nodes"][1]["id"] = json!("contar");
        v["nodes"][2]["id"] = json!("tiene-guion");
    });
    let issues = check(&def);
    assert_eq!(find(&issues, "node.id_duplicate").path, "/nodes/1/id");
    assert_eq!(find(&issues, "node.id_invalid").path, "/nodes/2/id");
}

#[test]
fn unknown_type_and_version_are_told_apart() {
    let issues = check(&tweak(|v| v["nodes"][0]["type"] = json!("const@7")));
    let issue = find(&issues, "node.unknown_version");
    assert_eq!(issue.path, "/nodes/0/type");
    assert!(issue.message.contains("[1]"), "{}", issue.message);

    let issues = check(&tweak(|v| v["nodes"][0]["type"] = json!("nada.de.esto")));
    assert!(
        find(&issues, "node.unknown_type")
            .message
            .contains("find_components")
    );

    let issues = check(&tweak(|v| v["nodes"][0]["type"] = json!("const@")));
    find(&issues, "node.type_invalid");
}

#[test]
fn params_are_checked_against_the_component_schema() {
    // Falta un campo obligatorio: la ruta es el objeto de parámetros.
    let issues = check(&tweak(|v| v["nodes"][1]["params"] = json!({})));
    assert_eq!(find(&issues, "params.invalid").path, "/nodes/1/params");

    // Tipo equivocado: la ruta baja hasta el campo.
    let def = tweak(|v| {
        v["nodes"][1] = json!({"id": "subio", "type": "flow.while",
            "params": {"cond": "true", "max_iterations": "muchas"}});
    });
    let issues = check(&def);
    assert!(
        issues
            .iter()
            .any(|i| i.code == "params.invalid" && i.path == "/nodes/1/params/max_iterations"),
        "{issues:#?}"
    );

    // Un parámetro desconocido también se rechaza.
    let issues = check(&tweak(|v| v["nodes"][0]["params"]["sobra"] = json!(1)));
    assert_eq!(find(&issues, "params.invalid").path, "/nodes/0/params");
}

/// Un workflow guardado puede nombrar un evento retirado: el motivo tiene que entenderse.
#[test]
fn a_retired_event_is_explained_in_triggers_and_nodes() {
    let def = tweak(|v| {
        v["triggers"] =
            json!([{"id": "h", "type": "trigger.hook", "params": {"event": "cli_finished"}}]);
        v["nodes"][1] = json!({"id": "subio", "type": "flow.wait_for_event",
            "params": {"event": "cli_stalled", "timeout": "1m"}});
    });
    let issues = check(&def);
    let retired: Vec<_> = issues
        .iter()
        .filter(|issue| issue.code == "event.retired")
        .collect();
    assert_eq!(retired.len(), 2, "{issues:#?}");
    assert!(retired.iter().any(|i| i.path == "/triggers/0/params/event"));
    assert!(retired.iter().any(|i| i.path == "/nodes/1/params/event"));
    assert!(retired[0].message.contains("ya no existe"));

    // Un evento que nunca existió sigue siendo un parámetro inválido.
    let issues = check(&tweak(|v| {
        v["triggers"] = json!([{"id": "h", "type": "trigger.hook", "params": {"event": "nada"}}]);
    }));
    find(&issues, "params.invalid");
}

#[test]
fn a_while_without_a_cap_is_rejected() {
    let def = tweak(|v| {
        v["nodes"][1] = json!({"id": "subio", "type": "flow.while", "params": {"cond": "true"}});
    });
    let issues = check(&def);
    assert!(
        issues
            .iter()
            .any(|i| i.code == "params.invalid" && i.message.contains("max_iterations")),
        "{issues:#?}"
    );
}

#[test]
fn broken_expressions_point_at_the_field() {
    let issues = check(&tweak(|v| {
        v["nodes"][1]["params"]["cond"] = json!("trigger.value >")
    }));
    assert_eq!(find(&issues, "expr.invalid").path, "/nodes/1/params/cond");

    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("Hola {{ x ")
    }));
    assert_eq!(
        find(&issues, "template.invalid").path,
        "/nodes/2/params/body"
    );
}

#[test]
fn plain_text_is_not_compiled_as_a_template() {
    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("a { b } c")
    }));
    assert_eq!(issues, vec![]);
}

#[test]
fn edges_must_use_real_ports() {
    let issues = check(&tweak(|v| v["edges"][1]["port"] = json!("quizas")));
    let issue = find(&issues, "edge.unknown_port");
    assert_eq!(issue.path, "/edges/1/port");
    assert!(issue.message.contains("true, false"), "{}", issue.message);

    let issues = check(&tweak(|v| v["edges"][1]["port"] = json!(null)));
    assert_eq!(find(&issues, "edge.port_required").path, "/edges/1/port");
}

#[test]
fn switch_ports_come_from_its_cases() {
    let def = tweak(|v| {
        v["nodes"][1] = json!({"id": "subio", "type": "flow.switch", "params": {
            "value": "trigger.value", "cases": [{"name": "alto", "equals": 10}]}});
        v["edges"][1]["port"] = json!("alto");
    });
    assert_eq!(check(&def), vec![]);
    let def = tweak(|v| {
        v["nodes"][1] = json!({"id": "subio", "type": "flow.switch", "params": {
            "value": "trigger.value", "cases": [{"name": "alto", "equals": 10}]}});
        v["edges"][1]["port"] = json!("default");
    });
    assert_eq!(check(&def), vec![]);
}

#[test]
fn self_loops_duplicates_and_unknown_ends_are_edge_errors() {
    let issues = check(&tweak(|v| v["edges"][0]["to"] = json!("contar")));
    assert_eq!(find(&issues, "edge.self_loop").path, "/edges/0");

    let issues = check(&tweak(|v| {
        let first = v["edges"][0].clone();
        v["edges"].as_array_mut().unwrap().push(first);
    }));
    assert_eq!(find(&issues, "edge.duplicate").path, "/edges/2");
}

#[test]
fn cycles_are_rejected_with_a_hint() {
    let issues = check(&tweak(|v| {
        v["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from": "avisar", "to": "contar"}));
    }));
    let issue = find(&issues, "graph.cycle");
    assert!(issue.message.contains("for_each"), "{}", issue.message);
    assert!(issue.message.contains("avisar"), "{}", issue.message);
}

#[test]
fn error_edges_need_on_error_route_and_vice_versa() {
    let issues = check(&tweak(|v| v["edges"][0]["when"] = json!("error")));
    assert_eq!(
        find(&issues, "edge.error_without_route").path,
        "/edges/0/when"
    );

    let issues = check(&tweak(|v| v["nodes"][0]["on_error"] = json!("route")));
    assert_eq!(
        find(&issues, "node.route_without_error_edge").path,
        "/nodes/0/on_error"
    );

    let def = tweak(|v| {
        v["nodes"][0]["on_error"] = json!("route");
        v["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from": "contar", "to": "avisar", "when": "error"}));
    });
    assert_eq!(check(&def), vec![]);
}

#[test]
fn node_options_are_validated() {
    let issues = check(&tweak(|v| {
        v["nodes"][0]["timeout"] = json!("rápido");
        v["nodes"][0]["retry"] = json!({"max": 50, "initial": "ya"});
    }));
    assert_eq!(
        find(&issues, "node.timeout_invalid").path,
        "/nodes/0/timeout"
    );
    assert!(issues.iter().any(|i| i.path == "/nodes/0/retry/max"));
    assert!(issues.iter().any(|i| i.path == "/nodes/0/retry/initial"));
    let issues = check(&tweak(|v| {
        v["nodes"][0]["timeout"] = json!("30s");
        v["nodes"][0]["retry"] = json!({"max": 3, "backoff": "exponential", "initial": "5s"});
    }));
    assert_eq!(issues, vec![]);
}

#[test]
fn nodes_can_only_read_what_runs_before_them() {
    // `avisar` lee a `contar` (antecesor): bien. `contar` lee a `avisar`: mal.
    let ok = tweak(|v| v["nodes"][2]["params"]["body"] = json!("{{ nodes.contar.output.unread }}"));
    assert_eq!(check(&ok), vec![]);

    let issues = check(&tweak(|v| {
        v["nodes"][0] = json!({"id": "contar", "type": "text.template",
            "params": {"template": "{{ nodes.avisar.output }}"}});
    }));
    assert_eq!(find(&issues, "expr.not_upstream").path, "/nodes/0/params");

    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{{ nodes.nadie.output }}")
    }));
    find(&issues, "expr.unknown_node");

    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{{ nodes }}")
    }));
    find(&issues, "expr.unknown_node");
}

#[test]
fn unknown_roots_inputs_and_variables_are_caught() {
    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{{ secretos.clave }}")
    }));
    find(&issues, "expr.unknown_variable");

    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{{ inputs.carpeta }}")
    }));
    find(&issues, "expr.unknown_input");
    let ok = tweak(|v| {
        v["inputs"] = json!({"type": "object", "properties": {"carpeta": {"type": "string"}}});
        v["nodes"][2]["params"]["body"] = json!("{{ inputs.carpeta }}");
    });
    assert_eq!(check(&ok), vec![]);

    let issues = check(&tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{{ vars.total }}")
    }));
    find(&issues, "expr.unknown_variable");
    let ok = tweak(|v| {
        v["nodes"].as_array_mut().unwrap().insert(
            1,
            json!({"id": "def", "type": "var.set", "params": {"name": "total", "value": 1}}),
        );
        v["edges"][0]["to"] = json!("def");
        v["edges"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!({"from": "def", "to": "subio"}));
        v["nodes"][3]["params"]["body"] = json!("{{ vars.total }}");
    });
    assert_eq!(check(&ok), vec![]);
}

#[test]
fn builtin_template_functions_are_not_flagged() {
    let ok = tweak(|v| {
        v["nodes"][2]["params"]["body"] = json!("{% for i in range(3) %}{{ i }}{% endfor %}");
    });
    assert_eq!(check(&ok), vec![]);
}

fn looped() -> Workflow {
    parse(json!({
        "schema": "boetos.workflow/v1", "id": "bucle", "name": "Bucle",
        "nodes": [
            {"id": "lista", "type": "const", "params": {"value": [1, 2, 3]}},
            {"id": "cada", "type": "flow.for_each", "params": {"items": "nodes.lista.output"}},
            {"id": "decir", "type": "log", "params": {"message": "Item {{ loop.item }}"}},
            {"id": "fin", "type": "log", "params": {"message": "Listo"}}
        ],
        "edges": [
            {"from": "lista", "to": "cada"},
            {"from": "cada", "to": "decir", "port": "each"},
            {"from": "cada", "to": "fin", "port": "done"}
        ]
    }))
}

#[test]
fn loop_bodies_see_the_loop_variable_and_nothing_else_does() {
    assert_eq!(check(&looped()), vec![]);

    let mut def = looped();
    def.nodes[3].params = json!({"message": "{{ loop.item }}"});
    let issues = check(&def);
    assert_eq!(
        find(&issues, "expr.loop_outside_loop").path,
        "/nodes/3/params"
    );
}

#[test]
fn a_loop_needs_a_body_that_does_not_rejoin() {
    let mut def = looped();
    def.edges
        .retain(|edge| edge.port.as_deref() != Some("each"));
    find(&check(&def), "loop.empty_body");

    let mut def = looped();
    def.edges
        .push(serde_json::from_value(json!({"from": "decir", "to": "fin"})).unwrap());
    find(&check(&def), "loop.body_escapes");
}

#[test]
fn llm_nodes_need_a_token_budget() {
    let with_llm = |tokens: u64| {
        tweak(|v| {
            v["nodes"][2] =
                json!({"id": "avisar", "type": "llm.call", "params": {"prompt": "Hola"}});
            v["permissions"] = json!({"llm": {"max_tokens_per_run": tokens}});
        })
    };
    let issues = check(&with_llm(0));
    assert_eq!(
        find(&issues, "permissions.missing").path,
        "/permissions/llm/max_tokens_per_run"
    );
    assert_eq!(check(&with_llm(2000)), vec![]);
}

#[test]
fn declared_permissions_must_be_well_formed() {
    let issues = check(&tweak(|v| {
        v["permissions"] = json!({
            "mcp": ["sin-herramienta", "a:b:c"],
            "net": ["https://x.com/ruta"],
            "fs": {"read": ["C:/datos/../secreto"], "write": [" "]}
        });
    }));
    let codes = codes(&issues);
    assert_eq!(
        codes
            .iter()
            .filter(|c| **c == "permissions.mcp_format")
            .count(),
        2,
        "{codes:?}"
    );
    assert!(codes.contains(&"permissions.net_format"));
    assert_eq!(
        codes
            .iter()
            .filter(|c| **c == "permissions.fs_path")
            .count(),
        2,
        "{codes:?}"
    );
    let ok = tweak(|v| {
        v["permissions"] = json!({"mcp": ["gmail:count_unread"], "net": ["api.ejemplo.com"],
            "fs": {"read": ["C:/datos"], "write": []}});
    });
    assert_eq!(check(&ok), vec![]);
}

#[test]
fn triggers_and_nodes_cannot_be_swapped() {
    let issues = check(&tweak(|v| v["nodes"][0]["type"] = json!("trigger.manual")));
    assert_eq!(find(&issues, "node.is_trigger").path, "/nodes/0/type");

    let issues = check(&tweak(|v| v["triggers"][0]["type"] = json!("notify.toast")));
    assert_eq!(
        find(&issues, "trigger.not_a_trigger").path,
        "/triggers/0/type"
    );
}

#[test]
fn a_poll_probe_must_exist_and_its_expressions_read_only_the_probe_side() {
    let issues = check(&tweak(|v| {
        v["triggers"][0]["params"]["probe"] = json!("nadie")
    }));
    assert_eq!(
        find(&issues, "trigger.probe_unknown_node").path,
        "/triggers/0/params/probe"
    );

    // La clave no puede leer un nodo que corre después de la sonda.
    let issues = check(&tweak(|v| {
        v["triggers"][0]["params"]["detect"]["key"] = json!("nodes.avisar.output");
    }));
    assert_eq!(
        find(&issues, "expr.not_upstream").path,
        "/triggers/0/params"
    );

    // Y una expresión rota en el disparador se señala en su campo.
    let issues = check(&tweak(|v| {
        v["triggers"][0]["params"]["detect"]["key"] = json!("nodes.contar.output.");
    }));
    assert_eq!(
        find(&issues, "expr.invalid").path,
        "/triggers/0/params/detect/key"
    );
}

#[test]
fn poll_detect_params_are_validated() {
    let issues = check(&tweak(|v| {
        v["triggers"][0]["params"]["detect"]["strategy"] = json!("siempre")
    }));
    assert!(
        issues
            .iter()
            .any(|i| i.path == "/triggers/0/params/detect/strategy"),
        "{issues:#?}"
    );
    let issues = check(&tweak(|v| {
        v["triggers"][0]["params"]["every"] = json!("rapido")
    }));
    assert!(
        issues.iter().any(|i| i.path == "/triggers/0/params/every"),
        "{issues:#?}"
    );
}

#[test]
fn workflow_hooks_must_name_the_observed_workflow() {
    let issues = check(&tweak(|v| {
        v["triggers"] =
            json!([{"id": "t", "type": "trigger.hook", "params": {"event": "workflow_failed"}}]);
    }));
    assert_eq!(
        find(&issues, "trigger.workflow_required").path,
        "/triggers/0/params/workflow"
    );
    let ok = tweak(|v| {
        v["triggers"] = json!([{"id": "t", "type": "trigger.hook",
            "params": {"event": "workflow_failed", "workflow": "otro"}}]);
    });
    assert_eq!(check(&ok), vec![]);
}

#[test]
fn trigger_ids_cannot_collide_with_node_ids() {
    let issues = check(&tweak(|v| v["triggers"][0]["id"] = json!("contar")));
    assert_eq!(find(&issues, "trigger.id_duplicate").path, "/triggers/0/id");
}

#[test]
fn concurrency_limits_are_coherent() {
    let issues = check(&tweak(|v| {
        v["concurrency"] = json!({"mode": "single", "max": 5})
    }));
    find(&issues, "concurrency.max_ignored");
    let issues = check(&tweak(|v| {
        v["concurrency"] = json!({"mode": "parallel", "max": 99})
    }));
    find(&issues, "concurrency.max_invalid");
    let ok = tweak(|v| v["concurrency"] = json!({"mode": "queued", "max": 5}));
    assert_eq!(check(&ok), vec![]);
}

#[test]
fn inputs_and_outputs_must_be_json_schemas() {
    let issues = check(&tweak(|v| v["inputs"] = json!("texto")));
    assert_eq!(find(&issues, "schema.not_object").path, "/inputs");
    let issues = check(&tweak(|v| v["outputs"] = json!({"type": "inexistente"})));
    assert_eq!(find(&issues, "schema.invalid").path, "/outputs");
}

#[test]
fn size_limits_are_enforced() {
    let issues = check(&tweak(|v| {
        let nodes: Vec<_> = (0..201)
            .map(|i| json!({"id": format!("n{i}"), "type": "log", "params": {"message": "x"}}))
            .collect();
        v["nodes"] = json!(nodes);
        v["edges"] = json!([]);
        v["triggers"] = json!([]);
    }));
    find(&issues, "nodes.too_many");
    let issues = check(&tweak(|v| v["nodes"] = json!([])));
    find(&issues, "nodes.empty");
}

// --- Sub-workflows ------------------------------------------------------------

struct Map(HashMap<String, Workflow>);

impl WorkflowLookup for Map {
    fn find(&self, id: &str) -> Option<Workflow> {
        self.0.get(id).cloned()
    }
}

fn calls(id: &str, target: Option<&str>) -> Workflow {
    let node = match target {
        Some(target) => {
            json!({"id": "llamar", "type": "flow.sub_workflow", "params": {"workflow": target}})
        }
        None => json!({"id": "llamar", "type": "log", "params": {"message": "hoja"}}),
    };
    parse(json!({"schema": "boetos.workflow/v1", "id": id, "name": id, "nodes": [node]}))
}

fn library(chain: &[&str]) -> Map {
    let mut all = HashMap::new();
    for (position, id) in chain.iter().enumerate() {
        all.insert(
            (*id).to_owned(),
            calls(id, chain.get(position + 1).copied()),
        );
    }
    Map(all)
}

#[test]
fn a_workflow_cannot_call_itself() {
    let def = calls("yo", Some("yo"));
    let issues = check(&def);
    assert_eq!(
        find(&issues, "sub_workflow.self_reference").path,
        "/nodes/0/params/workflow"
    );
}

#[test]
fn sub_workflows_must_exist() {
    let def = calls("raiz", Some("fantasma"));
    let issues = validate_sub_workflows(&def, &Map(HashMap::new()));
    assert_eq!(
        find(&issues, "sub_workflow.unknown").path,
        "/nodes/0/params/workflow"
    );
}

#[test]
fn sub_workflow_cycles_are_caught_across_workflows() {
    let mut lib = library(&["a", "b"]);
    lib.0.insert("b".into(), calls("b", Some("a")));
    let issues = validate_sub_workflows(&calls("a", Some("b")), &lib);
    find(&issues, "sub_workflow.cycle");
}

#[test]
fn sub_workflow_depth_is_capped() {
    // raíz → n1 → n2 → n3 → n4 → n5 → hoja: 6 niveles de llamada.
    let ids = ["raiz", "n1", "n2", "n3", "n4", "n5", "hoja"];
    let lib = library(&ids);
    let issues = validate_sub_workflows(&lib.0["raiz"], &lib);
    find(&issues, "sub_workflow.too_deep");

    // Con 5 niveles todavía entra.
    let ids = ["raiz", "n1", "n2", "n3", "n4", "hoja"];
    let lib = library(&ids);
    assert_eq!(validate_sub_workflows(&lib.0["raiz"], &lib), vec![]);
}

#[test]
fn a_file_watch_inside_the_declared_folders_is_valid() {
    let def = tweak(|v| {
        v["triggers"] = json!([{
            "id": "carpeta", "type": "trigger.file_watch",
            "params": {"path": "C:/Users/yo/Descargas", "glob": "*.pdf", "events": ["created"], "debounce_secs": 2}
        }]);
        v["permissions"]["fs"]["read"] = json!(["C:/Users/yo/Descargas"]);
        v["permissions"]["fs"]["write"] = json!([]);
    });
    let issues = check(&def);
    assert!(
        !codes(&issues).contains(&"trigger.file_watch_path"),
        "{issues:?}"
    );
    assert!(
        !codes(&issues).contains(&"trigger.file_watch_outside"),
        "{issues:?}"
    );
}

#[test]
fn a_file_watch_outside_the_declared_folders_or_with_dotdot_is_rejected() {
    let outside = tweak(|v| {
        v["triggers"] = json!([{
            "id": "carpeta", "type": "trigger.file_watch",
            "params": {"path": "C:/Windows/System32"}
        }]);
        v["permissions"]["fs"]["read"] = json!(["C:/Users/yo/Descargas"]);
        v["permissions"]["fs"]["write"] = json!([]);
    });
    assert_eq!(
        find(&check(&outside), "trigger.file_watch_outside").path,
        "/triggers/0/params/path"
    );

    let sneaky = tweak(|v| {
        v["triggers"] = json!([{
            "id": "carpeta", "type": "trigger.file_watch",
            "params": {"path": "C:/Users/yo/Descargas/../secreto", "glob": "../*.txt"}
        }]);
        v["permissions"]["fs"]["read"] = json!(["C:/Users/yo/Descargas"]);
        v["permissions"]["fs"]["write"] = json!([]);
    });
    let issues = check(&sneaky);
    assert!(
        codes(&issues).contains(&"trigger.file_watch_path"),
        "{issues:?}"
    );
    assert!(
        codes(&issues).contains(&"trigger.file_watch_glob"),
        "{issues:?}"
    );
}

#[test]
fn a_webhook_trigger_is_a_known_trigger_without_required_params() {
    let def = tweak(|v| {
        v["triggers"] = json!([{"id": "entrada", "type": "trigger.webhook", "params": {}}]);
    });
    let issues = check(&def);
    assert!(
        !codes(&issues).contains(&"trigger.not_a_trigger"),
        "{issues:?}"
    );
    assert!(
        !codes(&issues).contains(&"trigger.unknown_type"),
        "{issues:?}"
    );
}

#[test]
fn a_file_watch_workflow_cannot_require_inputs_without_defaults() {
    let def = tweak(|v| {
        v["triggers"] = json!([{
            "id": "carpeta", "type": "trigger.file_watch",
            "params": {"path": "C:/Users/yo/Descargas"}
        }]);
        v["permissions"]["fs"]["read"] = json!(["C:/Users/yo/Descargas"]);
        v["permissions"]["fs"]["write"] = json!([]);
        v["inputs"] = json!({"type": "object", "properties": {"ruta": {"type": "string"}}, "required": ["ruta"]});
    });
    assert_eq!(
        find(&check(&def), "trigger.inputs_required").path,
        "/inputs/required"
    );
}

#[test]
fn debounce_requires_the_restart_concurrency_mode() {
    let debounce = |mode: &str| {
        common::tweak(|value| {
            value["concurrency"] = json!({"mode": mode});
            value["nodes"][1] =
                json!({"id": "subio", "type": "flow.debounce", "params": {"quiet": "5s"}});
            value["edges"][1] = json!({"from": "subio", "to": "avisar"});
        })
    };
    let issues = validate(&debounce("single"), &Catalog::builtin());
    assert_eq!(common::codes(&issues), ["debounce.needs_restart"]);
    assert!(validate(&debounce("restart"), &Catalog::builtin()).is_empty());
}

#[test]
fn desktop_components_need_their_own_permissions_and_a_fixed_program() {
    let with = |node: serde_json::Value, permissions: serde_json::Value| {
        let definition = common::tweak(|value| {
            value["permissions"] = permissions;
            value["nodes"][2] = node;
        });
        common::codes(&validate(&definition, &Catalog::builtin()))
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let read = json!({"id": "avisar", "type": "clipboard.read", "params": {}});
    assert_eq!(
        with(read.clone(), json!({"clipboard": {"write": true}})),
        ["permissions.missing"]
    );
    assert!(with(read, json!({"clipboard": {"read": true}})).is_empty());
    let open = |app: &str| json!({"id": "avisar", "type": "app.open", "params": {"app": app}});
    let apps = json!({"apps": ["C:/x/a.exe"]});
    assert!(with(open("C:/x/a.exe"), apps.clone()).is_empty());
    assert_eq!(
        with(open("C:/x/b.exe"), apps.clone()),
        ["permissions.app_missing"]
    );
    assert_eq!(with(open("{{ trigger.value }}"), apps), ["app.not_fixed"]);
    assert_eq!(
        with(open("a.exe"), json!({"apps": ["a.exe"]})),
        ["permissions.app_path"]
    );
}

#[test]
fn unused_desktop_permissions_do_not_change_the_hash_of_a_definition() {
    let text = serde_json::to_string(&common::valid()).unwrap();
    assert!(
        !text.contains("clipboard") && !text.contains("\"apps\""),
        "{text}"
    );
}

#[test]
fn an_mcp_resource_must_be_fixed_and_declared() {
    let with = |uri: &str| {
        let definition = common::tweak(|value| {
            value["permissions"] = json!({"mcp_resources": ["notas:file:///a"]});
            value["nodes"][2] = json!({"id": "avisar", "type": "mcp.read_resource",
                "params": {"server": "notas", "uri": uri}});
        });
        common::codes(&validate(&definition, &Catalog::builtin()))
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(with("file:///a").is_empty());
    assert_eq!(with("file:///b"), ["permissions.mcp_missing"]);
    assert_eq!(with("{{ trigger.value }}"), ["mcp.not_fixed"]);
}

/// Códigos de `nodes`, encadenados en orden, con los permisos que hagan falta.
fn taint_codes(nodes: serde_json::Value) -> Vec<String> {
    let edges: Vec<_> = nodes
        .as_array()
        .unwrap()
        .windows(2)
        .map(|pair| {
            let mut edge = json!({"from": pair[0]["id"], "to": pair[1]["id"]});
            if pair[0]["type"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("human."))
            {
                edge["port"] = json!("approved");
            }
            edge
        })
        .collect();
    let definition = common::parse(json!({
        "schema": "boetos.workflow/v1", "id": "t", "name": "t",
        "triggers": [{"id": "manual", "type": "trigger.manual", "params": {}}],
        "permissions": {"net": ["a.com"], "fs": {"read": ["C:/x"]}, "llm": {"max_tokens_per_run": 100}},
        "nodes": nodes, "edges": edges,
    }));
    common::codes(&validate(&definition, &Catalog::builtin()))
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn untrusted_data_cannot_choose_a_path_or_a_url_even_through_variables() {
    let ask = json!({"id": "m", "type": "llm.call", "params": {"prompt": "x"}});
    let read = |path: &str| json!({"id": "f", "type": "file.read", "params": {"path": path}});
    assert_eq!(
        taint_codes(json!([ask, read("C:/x/{{ nodes.m.output.text }}")])),
        ["taint.untrusted"]
    );
    let through = json!([
        ask,
        {"id": "v", "type": "var.set", "params": {"name": "n", "value": "{{ nodes.m.output.text }}"}},
        read("C:/x/{{ vars.n }}")
    ]);
    assert_eq!(taint_codes(through), ["taint.untrusted"]);
    let url = json!([
        read("C:/x/a.txt"),
        {"id": "r", "type": "rss.read", "params": {"url": "https://a.com/?d={{ nodes.f.output.text }}"}}
    ]);
    assert_eq!(taint_codes(url), ["taint.untrusted"]);
}

#[test]
fn an_enum_of_the_model_or_a_review_by_the_person_are_accepted() {
    let ask = json!({"id": "m", "type": "llm.call", "params": {"prompt": "x",
        "output_schema": {"type": "object", "properties": {"cual": {"enum": ["a", "b"]}}}}});
    let read = |path: &str| json!({"id": "f", "type": "file.read", "params": {"path": path}});
    assert!(taint_codes(json!([ask, read("C:/x/{{ nodes.m.output.cual }}.txt")])).is_empty());
    let reviewed = json!([
        ask,
        {"id": "h", "type": "human.review_edit", "params": {"title": "t", "text": "{{ nodes.m.output.cual }}"}},
        read("C:/x/{{ nodes.h.output.text }}")
    ]);
    assert_eq!(taint_codes(reviewed), Vec::<String>::new());
}

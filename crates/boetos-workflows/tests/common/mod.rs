#![allow(dead_code)]

use boetos_workflows::{Issue, Workflow};
use serde_json::{Value, json};

/// Workflow válido de referencia: mide un contador cada 10 min y avisa solo si
/// subió (el caso del correo, con una constante como sonda).
pub fn valid() -> Workflow {
    parse(json!({
        "schema": "boetos.workflow/v1",
        "id": "correo_nuevo",
        "name": "Aviso de correo nuevo",
        "description": "Avisa cuando sube el contador de no leídos.",
        "triggers": [{
            "id": "sondeo",
            "type": "trigger.poll",
            "params": {
                "every": "10m",
                "probe": "contar",
                "detect": {"strategy": "changed", "key": "nodes.contar.output.unread", "prime_on_enable": true}
            }
        }],
        "nodes": [
            {"id": "contar", "type": "const", "params": {"value": {"unread": 3}}},
            {"id": "subio", "type": "flow.if", "params": {"cond": "trigger.value > trigger.previous"}},
            {"id": "avisar", "type": "notify.toast",
             "params": {"title": "Correo", "body": "Tenés {{ trigger.value }} sin leer"}}
        ],
        "edges": [
            {"from": "contar", "to": "subio"},
            {"from": "subio", "to": "avisar", "port": "true"}
        ]
    }))
}

pub fn parse(value: Value) -> Workflow {
    serde_json::from_value(value).expect("definición de prueba bien formada")
}

/// Aplica `change` sobre el JSON de [`valid`] y lo vuelve a leer.
pub fn tweak(change: impl FnOnce(&mut Value)) -> Workflow {
    let mut value = serde_json::to_value(valid()).unwrap();
    change(&mut value);
    parse(value)
}

/// Códigos de los problemas, ordenados, para comparar sin depender del orden.
pub fn codes(issues: &[Issue]) -> Vec<&str> {
    let mut codes: Vec<&str> = issues.iter().map(|issue| issue.code.as_str()).collect();
    codes.sort_unstable();
    codes
}

/// El problema con ese código; falla mostrando todos si no está.
pub fn find<'a>(issues: &'a [Issue], code: &str) -> &'a Issue {
    issues
        .iter()
        .find(|issue| issue.code == code)
        .unwrap_or_else(|| panic!("no hay «{code}» en {issues:#?}"))
}

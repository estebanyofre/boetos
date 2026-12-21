//! Plantillas de workflow incluidas: definiciones completas y válidas para
//! partir de algo que funciona, en vez de armar un grafo desde cero.
//!
//! `find_components` con categoría `template` las devuelve tal cual; quien las
//! toma cambia el `id` y ajusta los parámetros (la sonda, el horario, el
//! prompt) antes de proponerlas.

use crate::Workflow;

/// Las plantillas incluidas, en un orden estable.
pub fn templates() -> Vec<Workflow> {
    vec![when_value_changes(), daily_summary()]
}

/// Aviso cuando un valor medido cambia: sondeo cada 10 minutos que avisa solo
/// si el contador subió. La sonda lee el estado guardado del workflow; para
/// medir algo real hay que reemplazar `medir` por la lectura que haga falta.
fn when_value_changes() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "aviso_cuando_cambia",
        "name": "Aviso cuando cambia un valor",
        "description": "Mide un contador cada 10 minutos y avisa solo cuando el valor cambió.",
        "triggers": [{
            "id": "sondeo",
            "type": "trigger.poll",
            "params": {
                "every": "10m",
                "probe": "medir",
                "detect": {
                    "strategy": "changed",
                    "key": "nodes.medir.output",
                    "prime_on_enable": true
                }
            }
        }],
        "nodes": [
            {
                "id": "medir",
                "type": "state.get",
                "params": {"key": "contador", "default": 0}
            },
            {
                "id": "avisar",
                "type": "notify.toast",
                "params": {
                    "title": "Cambió el valor",
                    "body": "Ahora es {{ trigger.value }} (antes: {{ trigger.previous }})."
                }
            }
        ],
        "edges": [{"from": "medir", "to": "avisar"}]
    });
    serde_json::from_value(definition).expect("la plantilla «aviso cuando cambia» es válida")
}

/// Resumen diario a las 9:00: toma un texto de entrada, lo resume con el modelo
/// configurado y avisa con el resultado. El texto por defecto se cambia por el
/// que haga falta (por ejemplo, la salida de otro nodo).
fn daily_summary() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "resumen_diario",
        "name": "Resumen diario",
        "description": "Cada mañana a las 9 resume un texto con el modelo y avisa con el resultado.",
        "inputs": {
            "type": "object",
            "properties": {
                "texto": {
                    "type": "string",
                    "default": "Escribí acá el texto a resumir.",
                    "description": "Texto que se resume."
                }
            }
        },
        "triggers": [{
            "id": "manana",
            "type": "trigger.schedule",
            "params": {"cron": "0 9 * * *", "catchup": "once"}
        }],
        "permissions": {"llm": {"max_tokens_per_run": 1000}},
        "nodes": [
            {
                "id": "leer",
                "type": "param",
                "params": {"name": "texto"}
            },
            {
                "id": "resumir",
                "type": "llm.call",
                "params": {
                    "prompt": "Resumí en tres líneas: {{ nodes.leer.output }}",
                    "max_tokens": 400
                }
            },
            {
                "id": "avisar",
                "type": "notify.toast",
                "params": {
                    "title": "Resumen del día",
                    "body": "{{ nodes.resumir.output.text }}"
                }
            }
        ],
        "edges": [
            {"from": "leer", "to": "resumir"},
            {"from": "resumir", "to": "avisar"}
        ]
    });
    serde_json::from_value(definition).expect("la plantilla «resumen diario» es válida")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, validate::validate};

    #[test]
    fn every_template_is_valid() {
        let catalog = Catalog::builtin();
        for template in templates() {
            let issues = validate(&template, &catalog);
            assert!(issues.is_empty(), "{}: {issues:#?}", template.id);
        }
    }

    #[test]
    fn template_ids_are_stable_and_unique() {
        let templates = templates();
        assert_eq!(templates.len(), 2);
        assert_eq!(templates[0].id, "aviso_cuando_cambia");
        assert_eq!(templates[1].id, "resumen_diario");
    }
}

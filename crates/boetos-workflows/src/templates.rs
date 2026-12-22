//! Plantillas de workflow incluidas: definiciones completas y válidas para
//! partir de algo que funciona, en vez de armar un grafo desde cero.
//!
//! `find_components` con categoría `template` las devuelve tal cual; quien las
//! toma cambia el `id` y ajusta los parámetros (la sonda, el horario, el
//! prompt) antes de proponerlas.

use crate::Workflow;

/// Las plantillas incluidas, en un orden estable.
pub fn templates() -> Vec<Workflow> {
    vec![
        when_value_changes(),
        daily_summary(),
        new_mail(),
        file_summary(),
        folder_summary(),
        webhook_notice(),
    ]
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

/// Aviso de correo nuevo: cada 30 minutos lista la bandeja de entrada de Gmail con una
/// herramienta MCP de solo lectura y avisa por notificación y voz si hay correos que no
/// había visto. Está escrita para el servidor oficial de Google registrado como «Gmail»; con
/// otro cambian `server`, `tool`, `arguments`, `pattern` y `permissions.mcp`. Detecta por la
/// fecha del último mensaje de cada hilo (en la respuesta solo los mensajes llevan `date`),
/// así que una respuesta en un hilo conocido también cuenta y leer o borrar no dispara nada.
/// Los dos días de la búsqueda cubren el tiempo con la app cerrada.
fn new_mail() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "correo_nuevo_aviso",
        "name": "Aviso de correo nuevo",
        "description": "Cada 30 minutos revisa la bandeja de entrada de Gmail y avisa por notificación y por voz si llegaron correos nuevos.",
        "triggers": [{
            "id": "sondeo",
            "type": "trigger.poll",
            "params": {
                "every": "30m",
                "probe": "ids",
                "detect": {
                    "strategy": "unique",
                    "key": "nodes.ids.output",
                    "prime_on_enable": true
                }
            }
        }],
        "permissions": {"mcp": ["Gmail:search_threads"]},
        "nodes": [
            {
                "id": "buscar",
                "type": "mcp.query",
                "params": {
                    "server": "Gmail",
                    "tool": "search_threads",
                    "arguments": {
                        "query": "in:inbox -from:me newer_than:2d",
                        "pageSize": 50,
                        "view": "THREAD_VIEW_SUMMARY"
                    }
                }
            },
            {
                "id": "ids",
                "type": "text.regex",
                "params": {
                    "input": "{{ nodes.buscar.output.text }}",
                    "pattern": "\"date\":\\s*\"[^\"]+\"",
                    "mode": "extract"
                }
            },
            {
                "id": "avisar",
                "type": "notify.toast",
                "params": {
                    "title": "Correo nuevo",
                    "body": "Correos nuevos: {{ trigger.value | length }}."
                }
            },
            {
                "id": "decir",
                "type": "tts.speak",
                "params": {"text": "Correos nuevos: {{ trigger.value | length }}."}
            }
        ],
        "edges": [
            {"from": "buscar", "to": "ids"},
            {"from": "ids", "to": "avisar"},
            {"from": "ids", "to": "decir"}
        ]
    });
    serde_json::from_value(definition).expect("la plantilla «correo nuevo» es válida")
}

/// Lee un archivo de texto, lo resume con el modelo y guarda el resumen en otro
/// archivo. Las carpetas se declaran en `permissions.fs` y las rutas se pasan
/// como entradas.
fn file_summary() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "archivo_resumen",
        "name": "Resumir un archivo",
        "description": "Lee un archivo de texto, lo resume con el modelo y guarda el resumen en otro archivo.",
        "inputs": {
            "type": "object",
            "properties": {
                "origen": {"type": "string", "description": "Ruta absoluta del archivo a resumir."},
                "destino": {"type": "string", "description": "Ruta absoluta del resumen."}
            },
            "required": ["origen", "destino"]
        },
        "permissions": {
            "fs": {"read": ["C:/Users/yo/Documentos"], "write": ["C:/Users/yo/Documentos"]},
            "llm": {"max_tokens_per_run": 2000}
        },
        "nodes": [
            {"id": "leer", "type": "file.read", "params": {"path": "{{ inputs.origen }}"}},
            {
                "id": "resumir",
                "type": "llm.call",
                "params": {"prompt": "Resumí en cinco líneas: {{ nodes.leer.output.text }}", "max_tokens": 600}
            },
            {
                "id": "guardar",
                "type": "file.write",
                "params": {"path": "{{ inputs.destino }}", "text": "{{ nodes.resumir.output.text }}"}
            }
        ],
        "edges": [
            {"from": "leer", "to": "resumir"},
            {"from": "resumir", "to": "guardar"}
        ]
    });
    serde_json::from_value(definition).expect("la plantilla «resumir un archivo» es válida")
}

/// Vigila una carpeta y, por cada `.txt` nuevo, guarda al lado su resumen como
/// `.resumen.md` (otra extensión, para que no se dispare a sí mismo).
fn folder_summary() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "carpeta_resumen",
        "name": "Resumir lo que llega a una carpeta",
        "description": "Cuando aparece un archivo de texto en la carpeta, lo resume con el modelo y guarda el resumen al lado.",
        "triggers": [{
            "id": "carpeta",
            "type": "trigger.file_watch",
            "params": {"path": "C:/Users/yo/Documentos/Resumir", "glob": "*.txt", "events": ["created"]}
        }],
        "concurrency": {"mode": "queued", "max": 10},
        "permissions": {
            "fs": {"read": ["C:/Users/yo/Documentos/Resumir"], "write": ["C:/Users/yo/Documentos/Resumir"]},
            "llm": {"max_tokens_per_run": 2000}
        },
        "nodes": [
            {"id": "leer", "type": "file.read", "params": {"path": "{{ trigger.path }}"}},
            {
                "id": "resumir",
                "type": "llm.call",
                "params": {"prompt": "Resumí en cinco líneas: {{ nodes.leer.output.text }}", "max_tokens": 600}
            },
            {
                "id": "guardar",
                "type": "file.write",
                "params": {"path": "{{ trigger.path }}.resumen.md", "text": "{{ nodes.resumir.output.text }}"}
            }
        ],
        "edges": [
            {"from": "leer", "to": "resumir"},
            {"from": "resumir", "to": "guardar"}
        ]
    });
    serde_json::from_value(definition).expect("la plantilla «carpeta a resumen» es válida")
}

/// Un POST local con `{"mensaje": "…"}` muestra un aviso.
fn webhook_notice() -> Workflow {
    let definition = serde_json::json!({
        "schema": "boetos.workflow/v1",
        "id": "webhook_aviso",
        "name": "Avisar lo que llega por webhook",
        "description": "Otro programa de esta máquina hace un POST y aparece un aviso con su mensaje.",
        "inputs": {
            "type": "object",
            "properties": {"mensaje": {"type": "string", "maxLength": 500}},
            "required": ["mensaje"]
        },
        "triggers": [{"id": "entrada", "type": "trigger.webhook", "params": {}}],
        "nodes": [
            {"id": "leer", "type": "param", "params": {"name": "mensaje"}},
            {
                "id": "avisar",
                "type": "notify.toast",
                "params": {"title": "Llegó un aviso", "body": "{{ nodes.leer.output }}"}
            }
        ],
        "edges": [{"from": "leer", "to": "avisar"}]
    });
    serde_json::from_value(definition).expect("la plantilla «webhook a aviso» es válida")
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
        assert_eq!(templates.len(), 6);
        assert_eq!(templates[0].id, "aviso_cuando_cambia");
        assert_eq!(templates[1].id, "resumen_diario");
        assert_eq!(templates[2].id, "correo_nuevo_aviso");
        assert_eq!(templates[3].id, "archivo_resumen");
        assert_eq!(templates[4].id, "carpeta_resumen");
        assert_eq!(templates[5].id, "webhook_aviso");
    }
}

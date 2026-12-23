//! Resumen en lenguaje llano de un workflow, generado desde la definición.
//!
//! Lo lee la persona en la tarjeta de aprobación que propone el agente: qué lo
//! dispara, qué puede leer, qué puede escribir, a dónde envía datos, su riesgo
//! máximo y su costo. Todo sale de la definición y del catálogo, nunca del
//! texto del modelo.

use serde_json::{Value, json};

use crate::{
    Catalog, ComponentSpec, PermissionNeed, Risk, Workflow, WorkflowLookup,
    model::{Permissions, TriggerDef, split_kind},
    validate::sub_target,
};

/// Lo que la tarjeta de aprobación muestra, ya redactado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowSummaryText {
    /// Una línea por disparador.
    pub triggers: Vec<String>,
    /// Qué puede leer (rutas declaradas y lecturas del estado).
    pub reads: Vec<String>,
    /// Qué puede escribir (rutas declaradas y el estado del workflow).
    pub writes: Vec<String>,
    /// A dónde puede salir información (red, modelo, servidores MCP).
    pub sends: Vec<String>,
    /// Riesgo máximo entre sus nodos.
    pub risk: Risk,
    /// Costo en modelo, en lenguaje llano.
    pub cost: String,
    /// La lista plana de permisos declarados, para mostrar tal cual.
    pub permissions: Vec<String>,
}

fn clip_list(items: &mut Vec<String>, extra: impl Into<String>) {
    let item = extra.into();
    if !items.contains(&item) {
        items.push(item);
    }
}

/// Describe un disparador en una frase.
fn describe_trigger(trigger: &TriggerDef) -> String {
    let name = split_kind(&trigger.kind).map_or(trigger.kind.as_str(), |split| split.0);
    let params = &trigger.params;
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    match name {
        "trigger.manual" => "A mano, cuando la persona lo ejecuta.".into(),
        "trigger.agent" => "Cuando lo pide el agente en el chat.".into(),
        "trigger.schedule" => {
            let catchup = text("catchup");
            let catchup = if catchup.is_empty() { "once" } else { catchup };
            format!(
                "Por horario: «{}» (si se pierde un disparo: {}).",
                text("cron"),
                match catchup {
                    "skip" => "se descarta",
                    "all" => "se recuperan todos",
                    _ => "corre una vez al volver",
                }
            )
        }
        "trigger.interval" => format!("Cada {} desde el último run.", text("every")),
        "trigger.hook" => {
            let event = text("event");
            let workflow = text("workflow");
            if workflow.is_empty() {
                format!("Cuando ocurre «{event}».")
            } else {
                format!("Cuando «{workflow}» termina ({event}).")
            }
        }
        "trigger.poll" => {
            let detect = params.get("detect");
            let strategy = detect
                .and_then(|detect| detect.get("strategy"))
                .and_then(Value::as_str)
                .unwrap_or("changed");
            let strategy = match strategy {
                "unique" => "aparece un id nuevo",
                "greatest" => "el valor supera al mayor visto",
                _ => "el valor cambia",
            };
            format!("Mide cada {} y sigue solo si {strategy}.", text("every"))
        }
        other => format!("Disparador «{other}»."),
    }
}

/// Arma el resumen de `def` contra `catalog`.
///
/// # Parámetros
/// `def` es la definición a resumir (ya validada o no: un nodo desconocido
/// cuenta como riesgo `read` y se nombra igual).
pub fn summarize(def: &Workflow, catalog: &Catalog) -> WorkflowSummaryText {
    let mut summary = WorkflowSummaryText {
        triggers: def.triggers.iter().map(describe_trigger).collect(),
        reads: Vec::new(),
        writes: Vec::new(),
        sends: Vec::new(),
        risk: Risk::Read,
        cost: String::new(),
        permissions: Vec::new(),
    };
    for path in &def.permissions.fs.read {
        clip_list(&mut summary.reads, format!("Lee archivos de «{path}»."));
        summary.permissions.push(format!("leer: {path}"));
    }
    for path in &def.permissions.fs.write {
        clip_list(
            &mut summary.writes,
            format!("Escribe archivos en «{path}»."),
        );
        summary.permissions.push(format!("escribir: {path}"));
    }
    for domain in &def.permissions.net {
        clip_list(&mut summary.sends, format!("Envía datos a {domain}."));
        summary.permissions.push(format!("red: {domain}"));
    }
    for pair in &def.permissions.mcp {
        clip_list(
            &mut summary.sends,
            format!("Usa la herramienta MCP «{pair}»."),
        );
        summary.permissions.push(format!("mcp: {pair}"));
    }

    for resource in &def.permissions.mcp_resources {
        clip_list(
            &mut summary.reads,
            format!("Lee el recurso MCP «{resource}»."),
        );
        summary.permissions.push(format!("recurso mcp: {resource}"));
    }
    if def.permissions.clipboard.read {
        clip_list(&mut summary.reads, "Lee lo que haya en el portapapeles.");
        summary.permissions.push("portapapeles: leer".into());
    }
    if def.permissions.clipboard.write {
        clip_list(
            &mut summary.writes,
            "Reemplaza lo que haya en el portapapeles.",
        );
        summary.permissions.push("portapapeles: escribir".into());
    }
    for app in &def.permissions.apps {
        clip_list(&mut summary.writes, format!("Abre el programa «{app}»."));
        summary.permissions.push(format!("programa: {app}"));
    }

    let mut uses_model = false;
    for node in &def.nodes {
        let Some(spec) = catalog.resolve(&node.kind) else {
            continue;
        };
        summary.risk = summary.risk.max(approval_risk(spec));
        match spec.type_id.as_str() {
            "state.get" => clip_list(&mut summary.reads, "Lee su propio estado guardado."),
            "state.set" | "flow.throttle" | "data.dedupe" => {
                clip_list(&mut summary.writes, "Guarda valores en su propio estado.");
            }
            "llm.call" => {
                uses_model = true;
                clip_list(
                    &mut summary.sends,
                    "Envía el prompt al proveedor del modelo configurado.",
                );
            }
            "notify.toast" | "tts.speak" | "panel.show" => {
                clip_list(&mut summary.writes, "Te avisa (notificación, voz o chat).")
            }
            _ => {}
        }
    }
    if def.permissions.llm.max_tokens_per_run > 0 {
        summary.permissions.push(format!(
            "modelo: hasta {} tokens por ejecución",
            def.permissions.llm.max_tokens_per_run
        ));
    }
    summary.cost = if uses_model {
        format!(
            "Puede gastar hasta {} tokens del modelo por ejecución.",
            def.permissions.llm.max_tokens_per_run
        )
    } else {
        "No usa el modelo: sin costo de proveedor.".into()
    };
    summary
}

/// ¿`next` pide permisos que `current` no tenía? Compara lo declarado: rutas,
/// dominios, herramientas MCP y el tope de tokens (que no puede bajar para
/// considerarse ampliación; subirlo sí amplía).
pub fn widens_permissions(current: &Workflow, next: &Workflow) -> bool {
    fn superset(known: &[String], wanted: &[String]) -> bool {
        wanted.iter().any(|item| !known.contains(item))
    }
    superset(&current.permissions.fs.read, &next.permissions.fs.read)
        || superset(&current.permissions.fs.write, &next.permissions.fs.write)
        || superset(&current.permissions.net, &next.permissions.net)
        || superset(&current.permissions.mcp, &next.permissions.mcp)
        || superset(&current.permissions.apps, &next.permissions.apps)
        || superset(
            &current.permissions.mcp_resources,
            &next.permissions.mcp_resources,
        )
        || (next.permissions.clipboard.read && !current.permissions.clipboard.read)
        || (next.permissions.clipboard.write && !current.permissions.clipboard.write)
        || next.permissions.llm.max_tokens_per_run > current.permissions.llm.max_tokens_per_run
}

/// ¿`next` pide algo que **alguna** de las versiones guardadas no pedía? No queda registrado
/// cuál aprobó la persona, así que un borrador intermedio (por ejemplo, el que deja un
/// ensayo) no puede servir de base para ampliar permisos. Sin versiones guardadas, cualquier
/// permiso es una ampliación.
pub fn widens_any<'a>(versions: impl IntoIterator<Item = &'a Workflow>, next: &Workflow) -> bool {
    let mut versions = versions.into_iter().peekable();
    if versions.peek().is_none() {
        let mut nothing = next.clone();
        nothing.permissions = Permissions::default();
        return widens_permissions(&nothing, next);
    }
    versions.any(|version| widens_permissions(version, next))
}

/// `def` con los nodos y permisos de los sub-workflows que llama, a cualquier profundidad.
///
/// Es solo para analizar (riesgo, resumen, permisos), nunca para ejecutar ni guardar: lo que
/// hace un hijo lo aprueba quien aprueba al padre. Un hijo que `lookup` no encuentra se omite.
pub fn with_sub_workflows(def: &Workflow, lookup: &dyn WorkflowLookup) -> Workflow {
    fn join(into: &mut Vec<String>, from: Vec<String>) {
        for item in from {
            if !into.contains(&item) {
                into.push(item);
            }
        }
    }
    let mut all = def.clone();
    let mut seen = vec![def.id.clone()];
    let mut next = 0;
    while next < all.nodes.len() {
        let target = sub_target(&all.nodes[next]).map(str::to_owned);
        next += 1;
        let Some(id) = target.filter(|id| !seen.contains(id)) else {
            continue;
        };
        let child = lookup.find(&id);
        seen.push(id);
        let Some(child) = child else { continue };
        all.nodes.extend(child.nodes);
        let (mine, theirs) = (&mut all.permissions, child.permissions);
        join(&mut mine.fs.read, theirs.fs.read);
        join(&mut mine.fs.write, theirs.fs.write);
        join(&mut mine.net, theirs.net);
        join(&mut mine.mcp, theirs.mcp);
        join(&mut mine.mcp_resources, theirs.mcp_resources);
        join(&mut mine.apps, theirs.apps);
        mine.clipboard.read |= theirs.clipboard.read;
        mine.clipboard.write |= theirs.clipboard.write;
        mine.llm.max_tokens_per_run = mine
            .llm
            .max_tokens_per_run
            .saturating_add(theirs.llm.max_tokens_per_run);
    }
    all
}

/// Riesgo de un componente para quien aprueba. Uno que solo lee pero sale a la red (`rss.read`)
/// o a un servidor MCP cuenta como `external`: la dirección y los argumentos salen del equipo.
/// El motor sigue usando el riesgo del catálogo, que dice si se puede medir o repetir.
fn approval_risk(spec: &ComponentSpec) -> Risk {
    let leaves = spec
        .needs
        .iter()
        .any(|need| matches!(need, PermissionNeed::Net | PermissionNeed::Mcp));
    if leaves {
        spec.risk.max(Risk::External)
    } else {
        spec.risk
    }
}

/// Riesgo máximo de un workflow según el catálogo (desconocidos cuentan como lectura).
pub fn max_risk(def: &Workflow, catalog: &Catalog) -> Risk {
    def.nodes
        .iter()
        .filter_map(|node| catalog.resolve(&node.kind))
        .map(approval_risk)
        .max()
        .unwrap_or(Risk::Read)
}

/// Versión JSON compacta de un resumen, para depurar y probar.
pub fn summary_json(summary: &WorkflowSummaryText) -> Value {
    json!({
        "triggers": summary.triggers,
        "reads": summary.reads,
        "writes": summary.writes,
        "sends": summary.sends,
        "risk": summary.risk,
        "cost": summary.cost,
        "permissions": summary.permissions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates;

    #[test]
    fn the_summary_describes_triggers_risk_and_cost_without_the_model() {
        let catalog = Catalog::builtin();
        let daily = templates()
            .into_iter()
            .find(|template| template.id == "resumen_diario")
            .unwrap();
        let text = summarize(&daily, &catalog);
        assert_eq!(text.triggers.len(), 1);
        assert!(
            text.triggers[0].contains("09")
                || text.triggers[0].contains("cron")
                || text.triggers[0].contains("9"),
            "{:?}",
            text.triggers
        );
        assert_eq!(
            text.risk,
            Risk::External,
            "llm.call manda datos al proveedor"
        );
        assert!(
            text.sends.iter().any(|line| line.contains("proveedor")),
            "{:?}",
            text.sends
        );
        assert!(text.cost.contains("1000"), "{}", text.cost);
        assert!(
            text.permissions.iter().any(|line| line.contains("modelo")),
            "{:?}",
            text.permissions
        );
    }

    #[test]
    fn a_read_only_poll_summary_has_no_sends_and_no_cost() {
        let catalog = Catalog::builtin();
        let poll = templates()
            .into_iter()
            .find(|template| template.id == "aviso_cuando_cambia")
            .unwrap();
        let text = summarize(&poll, &catalog);
        assert!(text.triggers[0].contains("cambia"), "{:?}", text.triggers);
        assert!(
            text.reads.iter().any(|line| line.contains("estado")),
            "{:?}",
            text.reads
        );
        // El aviso es de riesgo `notify`: escribir/avisar no es enviar fuera.
        assert_eq!(text.risk, Risk::Notify);
        assert!(text.sends.is_empty(), "{:?}", text.sends);
        assert!(text.cost.contains("No usa el modelo"), "{}", text.cost);
    }

    #[test]
    fn the_card_says_that_it_reads_the_clipboard_and_opens_programs() {
        let catalog = Catalog::builtin();
        let base = crate::templates().remove(0);
        let mut wider = base.clone();
        wider.permissions.clipboard.read = true;
        wider.permissions.apps = vec!["C:/x/a.exe".into()];
        let text = summarize(&wider, &catalog);
        assert!(
            text.reads.iter().any(|line| line.contains("portapapeles")),
            "{:?}",
            text.reads
        );
        assert!(
            text.writes.iter().any(|line| line.contains("C:/x/a.exe")),
            "{:?}",
            text.writes
        );
        assert!(widens_permissions(&base, &wider));
        assert!(!widens_permissions(&wider, &base));
    }

    #[test]
    fn an_intermediate_draft_does_not_hide_a_widening() {
        let approved = crate::templates().remove(0);
        let mut draft = approved.clone();
        draft.permissions.net = vec!["a.com".into()];
        assert!(!widens_permissions(&draft, &draft));
        assert!(widens_any([&approved, &draft], &draft));
        assert!(!widens_any([&approved], &approved));
        // Sin versión previa, pedir permisos ya es ampliar.
        assert!(widens_any([], &draft));
        let mut plain = approved.clone();
        plain.permissions = Permissions::default();
        assert!(!widens_any([], &plain));
    }

    #[test]
    fn a_parent_inherits_the_risk_and_permissions_of_its_children() {
        struct Saved(Vec<Workflow>);
        impl WorkflowLookup for Saved {
            fn find(&self, id: &str) -> Option<Workflow> {
                self.0.iter().find(|def| def.id == id).cloned()
            }
        }
        let calls = |id: &str, target: &str| -> Workflow {
            let mut def = crate::templates().remove(0);
            def.id = id.into();
            def.permissions = Permissions::default();
            def.nodes = vec![
                serde_json::from_value(json!({
                    "id": "n", "type": "flow.sub_workflow", "params": {"workflow": target}
                }))
                .unwrap(),
            ];
            def
        };
        let mut leaf = calls("hoja", "padre");
        leaf.nodes.push(
            serde_json::from_value(
                json!({"id": "f", "type": "rss.read", "params": {"url": "https://a.com/f"}}),
            )
            .unwrap(),
        );
        leaf.permissions.net = vec!["a.com".into()];
        let parent = calls("padre", "medio");
        let catalog = Catalog::builtin();
        assert_eq!(max_risk(&parent, &catalog), Risk::Read);
        // `hoja` vuelve a llamar a `padre`: el ciclo no cuelga el análisis.
        let all = with_sub_workflows(&parent, &Saved(vec![calls("medio", "hoja"), leaf]));
        assert_eq!(max_risk(&all, &catalog), Risk::External);
        assert_eq!(all.permissions.net, ["a.com"]);
    }

    #[test]
    fn widening_permissions_is_detected_in_both_directions() {
        let mut base = templates().remove(0);
        assert!(!widens_permissions(&base, &base), "igual no amplía");
        let mut wider = base.clone();
        wider.permissions.net = vec!["api.ejemplo.com".into()];
        assert!(widens_permissions(&base, &wider), "un dominio nuevo amplía");
        assert!(
            !widens_permissions(&wider, &base),
            "quitar un dominio no amplía"
        );
        base.permissions.llm.max_tokens_per_run = 500;
        wider.permissions.net.clear();
        wider.permissions.llm.max_tokens_per_run = 900;
        assert!(
            widens_permissions(&base, &wider),
            "subir el tope de tokens amplía"
        );
        wider.permissions.llm.max_tokens_per_run = 100;
        assert!(
            !widens_permissions(&base, &wider),
            "bajar el tope no amplía"
        );
    }
}

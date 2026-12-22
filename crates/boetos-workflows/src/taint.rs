//! Contenido no confiable: lo que viene de un modelo, de la red, de un archivo,
//! del portapapeles o de un webhook no puede decidir **a qué** ruta o dirección
//! actúa un workflow.
//!
//! El análisis es estático, sobre las referencias de la definición: parte de las
//! fuentes, propaga por nodos, variables, estado y bucles, y señala las que
//! llegan a una ruta de `file.*` o a una URL. Hay dos caminos admitidos para
//! usar un dato así: un campo con `enum` en el `output_schema` de `llm.call`
//! (solo puede valer lo que la definición lista), o una pausa `human.*`, cuya
//! salida ya la miró la persona.

use std::collections::{BTreeSet, HashSet};

use serde_json::Value;

use crate::{
    catalog::Catalog,
    expr::Expressions,
    model::{Node, Workflow, split_kind},
    validate::{Issue, expression_sites},
};

/// Componentes cuya salida la escribe algo externo.
const SOURCES: [&str; 10] = [
    "llm.call",
    "http.request",
    "rss.read",
    "mcp.call",
    "mcp.query",
    "mcp.read_resource",
    "clipboard.read",
    "file.read",
    "flow.sub_workflow",
    "flow.wait_for_event",
];

/// Parámetros que eligen sobre qué actúa un componente.
fn sinks(type_id: &str) -> &'static [&'static str] {
    match type_id {
        "http.request" | "rss.read" | "url.open" => &["url"],
        kind if kind.starts_with("file.") => &["path", "from", "to"],
        _ => &[],
    }
}

fn type_id(node: &Node) -> &str {
    split_kind(&node.kind).map_or(node.kind.as_str(), |(name, _)| name)
}

/// Un nombre fijo (`var.set`, `state.set`…); `None` si es una plantilla.
fn fixed<'a>(node: &'a Node, key: &str) -> Option<&'a str> {
    node.params
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.contains("{{") && !text.contains("{%"))
}

struct Taint<'a> {
    def: &'a Workflow,
    inputs: BTreeSet<String>,
    nodes: HashSet<String>,
    vars: HashSet<String>,
    state: HashSet<String>,
    all_vars: bool,
    all_state: bool,
    loops: bool,
}

impl Taint<'_> {
    /// ¿Leer `path` (`nodes.a.output.x`) trae contenido no confiable?
    fn path(&self, path: &str) -> bool {
        let mut parts = path.split('.');
        let root = parts.next().unwrap_or_default();
        let name = parts.next();
        match (root, name) {
            ("nodes", Some(id)) => {
                self.nodes.contains(id) && !self.enum_field(id, parts.collect::<Vec<_>>())
            }
            ("nodes", None) => !self.nodes.is_empty(),
            ("vars", Some(name)) => self.all_vars || self.vars.contains(name),
            ("vars", None) => self.all_vars || !self.vars.is_empty(),
            ("state", Some(name)) => self.all_state || self.state.contains(name),
            ("state", None) => self.all_state || !self.state.is_empty(),
            ("inputs", Some(name)) => self.inputs.contains(name),
            ("inputs", None) => !self.inputs.is_empty(),
            ("trigger", Some(field)) => {
                matches!(field, "body" | "detail" | "value" | "previous")
            }
            ("trigger", None) => true,
            ("loop", _) => self.loops,
            _ => false,
        }
    }

    /// `nodes.<id>.output.<campo>` de un `llm.call` cuyo esquema lo limita a un
    /// `enum`: el modelo elige, pero solo entre los valores de la definición.
    fn enum_field(&self, id: &str, rest: Vec<&str>) -> bool {
        let Some(node) = self.def.nodes.iter().find(|node| node.id == id) else {
            return false;
        };
        if type_id(node) != "llm.call" || rest.first() != Some(&"output") || rest.len() < 2 {
            return false;
        }
        let mut schema = node.params.get("output_schema");
        for field in &rest[1..] {
            schema = schema.and_then(|s| s.get("properties")?.get(field));
        }
        schema.is_some_and(|s| s.get("enum").is_some() || s.get("const").is_some())
    }
}

/// Las referencias de una plantilla o expresión; vacío si no compila (de eso ya
/// avisa la validación).
fn paths(expr: &Expressions, text: &str, is_expr: bool) -> BTreeSet<String> {
    let found = if is_expr {
        expr.check_expression(text)
    } else {
        expr.check_template(text)
    };
    found.unwrap_or_default()
}

fn analyze<'a>(
    def: &'a Workflow,
    catalog: &Catalog,
    expr: &Expressions,
    tainted_inputs: &BTreeSet<String>,
) -> Taint<'a> {
    let mut inputs = tainted_inputs.clone();
    let webhook = def.triggers.iter().any(|trigger| {
        split_kind(&trigger.kind).is_some_and(|(name, _)| name == "trigger.webhook")
    });
    if webhook && let Some(properties) = def.inputs.get("properties").and_then(Value::as_object) {
        inputs.extend(
            properties
                .iter()
                .filter(|(_, schema)| schema.get("enum").is_none())
                .map(|(name, _)| name.clone()),
        );
    }
    let mut taint = Taint {
        def,
        inputs,
        nodes: HashSet::new(),
        vars: HashSet::new(),
        state: HashSet::new(),
        all_vars: false,
        all_state: false,
        loops: false,
    };
    // Punto fijo: cada vuelta solo agrega, así que termina.
    loop {
        let before = (
            taint.nodes.len(),
            taint.vars.len(),
            taint.state.len(),
            taint.all_vars,
            taint.all_state,
            taint.loops,
        );
        for node in &def.nodes {
            let Some(spec) = catalog.resolve(&node.kind) else {
                continue;
            };
            let kind = spec.type_id.as_str();
            if kind.starts_with("human.") {
                continue;
            }
            let reads = expression_sites(spec, &node.params)
                .iter()
                .any(|(_, _, text, is_expr)| {
                    paths(expr, text, *is_expr)
                        .iter()
                        .any(|path| taint.path(path))
                });
            let named = match kind {
                "param" => fixed(node, "name").is_some_and(|name| taint.inputs.contains(name)),
                "var.get" => fixed(node, "name").is_some_and(|name| taint.vars.contains(name)),
                "state.get" => {
                    taint.all_state
                        || fixed(node, "key").is_some_and(|key| taint.state.contains(key))
                }
                _ => false,
            };
            // Lo que devuelve un contenedor sale de su cuerpo.
            let body = !spec.body_ports().is_empty()
                && body_of(def, &node.id, spec.body_ports())
                    .iter()
                    .any(|id| taint.nodes.contains(id));
            if SOURCES.contains(&kind) || reads || named || body {
                taint.nodes.insert(node.id.clone());
                match kind {
                    "var.set" => match fixed(node, "name") {
                        Some(name) => {
                            taint.vars.insert(name.to_owned());
                        }
                        None => taint.all_vars = true,
                    },
                    "state.set" => match fixed(node, "key") {
                        Some(key) => {
                            taint.state.insert(key.to_owned());
                        }
                        None => taint.all_state = true,
                    },
                    "flow.for_each" => taint.loops = true,
                    _ => {}
                }
            }
        }
        let after = (
            taint.nodes.len(),
            taint.vars.len(),
            taint.state.len(),
            taint.all_vars,
            taint.all_state,
            taint.loops,
        );
        if before == after {
            return taint;
        }
    }
}

/// Los nodos del cuerpo de un contenedor: lo que se alcanza desde sus puertos.
fn body_of(def: &Workflow, id: &str, ports: &[&str]) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut pending: Vec<&str> = def
        .edges
        .iter()
        .filter(|edge| edge.from == id && ports.contains(&edge.port.as_deref().unwrap_or("out")))
        .map(|edge| edge.to.as_str())
        .collect();
    while let Some(next) = pending.pop() {
        if found.insert(next.to_owned()) {
            pending.extend(
                def.edges
                    .iter()
                    .filter(|edge| edge.from == next)
                    .map(|edge| edge.to.as_str()),
            );
        }
    }
    found
}

/// Las rutas y URLs de `def` que reciben contenido no confiable.
/// `tainted_inputs` son las entradas que quien lo llama ya sabe que lo son.
pub(crate) fn taint_issues(
    def: &Workflow,
    catalog: &Catalog,
    tainted_inputs: &BTreeSet<String>,
) -> Vec<Issue> {
    let expr = Expressions::new();
    let taint = analyze(def, catalog, &expr, tainted_inputs);
    let mut issues = Vec::new();
    for (position, node) in def.nodes.iter().enumerate() {
        let Some(spec) = catalog.resolve(&node.kind) else {
            continue;
        };
        let targets = sinks(&spec.type_id);
        for (_, dotted, text, is_expr) in expression_sites(spec, &node.params) {
            if !targets.contains(&dotted.as_str()) {
                continue;
            }
            if let Some(path) = paths(&expr, &text, is_expr)
                .into_iter()
                .find(|path| taint.path(path))
            {
                issues.push(Issue {
                    path: format!("/nodes/{position}/params/{dotted}"),
                    code: "taint.untrusted".into(),
                    message: format!(
                        "«{}»: `{dotted}` recibe contenido no confiable (`{path}`). Usá un campo `enum` de `llm.call`, elegí entre valores fijos con `flow.switch` o pasalo por una pausa `human.*`.",
                        node.id
                    ),
                });
            }
        }
    }
    issues
}

/// Qué entradas de un `flow.sub_workflow` (`node`) reciben contenido no
/// confiable del workflow que llama.
pub(crate) fn tainted_call_inputs(
    def: &Workflow,
    catalog: &Catalog,
    node: &str,
    tainted_inputs: &BTreeSet<String>,
) -> BTreeSet<String> {
    let expr = Expressions::new();
    let taint = analyze(def, catalog, &expr, tainted_inputs);
    def.nodes
        .iter()
        .find(|candidate| candidate.id == node)
        .and_then(|node| node.params.get("inputs")?.as_object())
        .into_iter()
        .flatten()
        .filter(|(_, value)| {
            value.as_str().is_some_and(|text| {
                (text.contains("{{") || text.contains("{%"))
                    && paths(&expr, text, false)
                        .iter()
                        .any(|path| taint.path(path))
            })
        })
        .map(|(name, _)| name.clone())
        .collect()
}

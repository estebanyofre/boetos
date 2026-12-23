//! Validación de un workflow contra el catálogo.
//!
//! [`validate`] devuelve **todos** los problemas de una vez (no el primero),
//! cada uno con la ruta JSON exacta (`/nodes/2/params/cond`) y un código
//! estable. Está pensado para que un modelo lea la lista, corrija y reintente
//! sin adivinar. No ejecuta nada: ni expresiones ni componentes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use petgraph::{
    Direction,
    algo::tarjan_scc,
    graph::{DiGraph, NodeIndex},
    visit::EdgeRef,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::engine::scheduler::MIN_TRIGGER_SECS;
use crate::model::ConcurrencyMode;

use crate::{
    catalog::{Catalog, Category, ComponentSpec, PermissionNeed, RETIRED_EVENTS},
    expr::{ExprError, Expressions, ROOTS, is_template},
    model::{
        EdgeWhen, MAX_DEFINITION_BYTES, MAX_EDGES, MAX_NODES, MAX_SUBWORKFLOW_DEPTH, MAX_TRIGGERS,
        OnError, SCHEMA, Workflow, is_identifier, split_kind,
    },
};

/// Nombres que `minijinja` trae de fábrica y que no son datos del workflow.
const GLOBALS: [&str; 7] = [
    "range",
    "dict",
    "namespace",
    "cycler",
    "joiner",
    "debug",
    "lipsum",
];

/// Un problema de la definición.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Issue {
    /// Puntero JSON dentro de la definición (`/nodes/2/params/cond`).
    pub path: String,
    /// Código estable, para filtrar o traducir (`edge.unknown_port`).
    pub code: String,
    /// Explicación en español, con lo necesario para corregir.
    pub message: String,
}

/// Busca otros workflows por id, para validar sub-workflows.
pub trait WorkflowLookup {
    fn find(&self, id: &str) -> Option<Workflow>;
}

/// Valida `def` contra `catalog`. Lista vacía = válido.
pub fn validate(def: &Workflow, catalog: &Catalog) -> Vec<Issue> {
    let mut run = Run::new(def, catalog);
    run.header();
    run.ids();
    run.nodes();
    run.edges();
    run.graph();
    run.references();
    run.triggers();
    run.permissions();
    run.concurrency();
    run.issues
        .extend(crate::taint::taint_issues(def, catalog, &BTreeSet::new()));
    run.issues
}

/// Comprueba las llamadas a otros workflows: que existan, que no formen un
/// ciclo y que no superen [`MAX_SUBWORKFLOW_DEPTH`].
pub fn validate_sub_workflows(def: &Workflow, lookup: &dyn WorkflowLookup) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (index, node) in def.nodes.iter().enumerate() {
        let Some(target) = sub_target(node) else {
            continue;
        };
        let path = format!("/nodes/{index}/params/workflow");
        let mut stack = vec![def.id.clone()];
        match depth_of(target, lookup, &mut stack) {
            Ok(depth) if depth + 1 > MAX_SUBWORKFLOW_DEPTH => issues.push(Issue {
                path,
                code: "sub_workflow.too_deep".into(),
                message: format!(
                    "«{target}» anida sub-workflows hasta {} niveles; el máximo es {MAX_SUBWORKFLOW_DEPTH}.",
                    depth + 1
                ),
            }),
            Ok(_) => {}
            Err(SubError::Missing(id)) => issues.push(Issue {
                path,
                code: "sub_workflow.unknown".into(),
                message: format!("El workflow «{id}» no existe."),
            }),
            Err(SubError::Cycle(id)) => issues.push(Issue {
                path,
                code: "sub_workflow.cycle".into(),
                message: format!("Llamar a «{target}» forma un ciclo que vuelve a «{id}»."),
            }),
        }
    }
    issues
}

enum SubError {
    Missing(String),
    Cycle(String),
}

pub(crate) fn sub_target(node: &crate::model::Node) -> Option<&str> {
    let (name, _) = split_kind(&node.kind)?;
    (name == "flow.sub_workflow")
        .then(|| node.params.get("workflow").and_then(Value::as_str))
        .flatten()
}

/// Profundidad de anidamiento por debajo de `id` (0 si no llama a nadie).
fn depth_of(
    id: &str,
    lookup: &dyn WorkflowLookup,
    stack: &mut Vec<String>,
) -> Result<usize, SubError> {
    if stack.iter().any(|seen| seen == id) {
        return Err(SubError::Cycle(id.to_owned()));
    }
    let def = lookup
        .find(id)
        .ok_or_else(|| SubError::Missing(id.to_owned()))?;
    stack.push(id.to_owned());
    let mut deepest = 0;
    for node in &def.nodes {
        if let Some(target) = sub_target(node) {
            deepest = deepest.max(1 + depth_of(target, lookup, stack)?);
        }
    }
    stack.pop();
    Ok(deepest)
}

/// Estado de una pasada de validación.
struct Run<'a> {
    def: &'a Workflow,
    catalog: &'a Catalog,
    expr: Expressions,
    issues: Vec<Issue>,
    /// id de nodo → posición en `def.nodes`.
    index: HashMap<&'a str, usize>,
    /// Ficha de cada nodo, si su tipo se resolvió.
    specs: Vec<Option<&'a ComponentSpec>>,
    /// Grafo de control (solo con aristas válidas).
    graph: DiGraph<usize, ()>,
    ancestors: Vec<BTreeSet<usize>>,
    in_loop: Vec<bool>,
    /// Nombres de variables definidos por algún `var.set`.
    var_names: BTreeSet<&'a str>,
}

impl<'a> Run<'a> {
    fn new(def: &'a Workflow, catalog: &'a Catalog) -> Self {
        let mut index = HashMap::new();
        for (position, node) in def.nodes.iter().enumerate() {
            index.entry(node.id.as_str()).or_insert(position);
        }
        let specs = def
            .nodes
            .iter()
            .map(|node| catalog.resolve(&node.kind))
            .collect();
        let var_names = def
            .nodes
            .iter()
            .filter(|node| split_kind(&node.kind).is_some_and(|(name, _)| name == "var.set"))
            .filter_map(|node| node.params.get("name").and_then(Value::as_str))
            .collect();
        Self {
            def,
            catalog,
            expr: Expressions::new(),
            issues: Vec::new(),
            index,
            specs,
            graph: DiGraph::new(),
            ancestors: vec![BTreeSet::new(); def.nodes.len()],
            in_loop: vec![false; def.nodes.len()],
            var_names,
        }
    }

    fn issue(&mut self, path: impl Into<String>, code: &str, message: impl Into<String>) {
        self.issues.push(Issue {
            path: path.into(),
            code: code.into(),
            message: message.into(),
        });
    }

    // --- Cabecera y límites ---------------------------------------------------

    fn header(&mut self) {
        let def = self.def;
        if def.schema != SCHEMA {
            self.issue(
                "/schema",
                "schema.unsupported",
                format!("El esquema debe ser «{SCHEMA}», no «{}».", def.schema),
            );
        }
        if !is_identifier(&def.id) {
            self.issue(
                "/id",
                "id.invalid",
                "El id debe empezar con una letra o «_» y seguir con letras, números o «_» (hasta 64).",
            );
        }
        if def.name.trim().is_empty() || def.name.chars().count() > 120 {
            self.issue(
                "/name",
                "name.invalid",
                "El nombre es obligatorio y de hasta 120 caracteres.",
            );
        }
        if def.nodes.is_empty() {
            self.issue(
                "/nodes",
                "nodes.empty",
                "El workflow necesita al menos un nodo.",
            );
        }
        if def.nodes.len() > MAX_NODES {
            self.issue(
                "/nodes",
                "nodes.too_many",
                format!(
                    "Tiene {} nodos; el máximo es {MAX_NODES}. Dividilo con sub-workflows.",
                    def.nodes.len()
                ),
            );
        }
        if def.edges.len() > MAX_EDGES {
            self.issue(
                "/edges",
                "edges.too_many",
                format!("El máximo es {MAX_EDGES} aristas."),
            );
        }
        if def.triggers.len() > MAX_TRIGGERS {
            self.issue(
                "/triggers",
                "triggers.too_many",
                format!("El máximo es {MAX_TRIGGERS} disparadores."),
            );
        }
        if def.serialized_len() > MAX_DEFINITION_BYTES {
            self.issue(
                "",
                "definition.too_large",
                format!("La definición supera {} KiB.", MAX_DEFINITION_BYTES / 1024),
            );
        }
        for (path, schema) in [("/inputs", &def.inputs), ("/outputs", &def.outputs)] {
            if schema.is_null() {
                continue;
            }
            if !schema.is_object() {
                self.issue(
                    path,
                    "schema.not_object",
                    "Debe ser un JSON Schema (objeto).",
                );
            } else if let Err(error) = jsonschema::meta::validate(schema) {
                self.issue(
                    path,
                    "schema.invalid",
                    format!("No es un JSON Schema válido: {error}"),
                );
            }
        }
    }

    fn ids(&mut self) {
        let def = self.def;
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        for (position, node) in def.nodes.iter().enumerate() {
            let path = format!("/nodes/{position}/id");
            if !is_identifier(&node.id) {
                self.issue(
                    &path,
                    "node.id_invalid",
                    format!(
                        "«{}» no sirve como id: usá letras, números y «_», sin empezar con número.",
                        node.id
                    ),
                );
            }
            if seen.insert(&node.id, "nodo").is_some() {
                self.issue(
                    &path,
                    "node.id_duplicate",
                    format!("Hay más de un nodo «{}».", node.id),
                );
            }
        }
        for (position, trigger) in def.triggers.iter().enumerate() {
            let path = format!("/triggers/{position}/id");
            if !is_identifier(&trigger.id) {
                self.issue(
                    &path,
                    "trigger.id_invalid",
                    format!("«{}» no sirve como id.", trigger.id),
                );
            }
            if seen.insert(&trigger.id, "disparador").is_some() {
                self.issue(
                    &path,
                    "trigger.id_duplicate",
                    format!("El id «{}» ya está usado.", trigger.id),
                );
            }
        }
    }

    // --- Nodos ----------------------------------------------------------------

    fn nodes(&mut self) {
        let def = self.def;
        let mut validators: HashMap<(String, u32), Option<jsonschema::Validator>> = HashMap::new();
        for (position, node) in def.nodes.iter().enumerate() {
            let base = format!("/nodes/{position}");
            let Some(spec) = self.specs[position] else {
                self.unknown_type(&format!("{base}/type"), &node.kind);
                continue;
            };
            if spec.category == Category::Trigger {
                self.issue(
                    format!("{base}/type"),
                    "node.is_trigger",
                    format!(
                        "«{}» es un disparador: va en `triggers`, no en `nodes`.",
                        spec.type_id
                    ),
                );
                continue;
            }
            self.check_params(
                &mut validators,
                spec,
                &node.params,
                &format!("{base}/params"),
            );
            self.check_node_options(position, node);
            if let Some(target) = sub_target(node)
                && target == def.id
            {
                self.issue(
                    format!("{base}/params/workflow"),
                    "sub_workflow.self_reference",
                    "Un workflow no puede llamarse a sí mismo.",
                );
            }
        }
    }

    fn unknown_type(&mut self, path: &str, kind: &str) {
        let Some((name, version)) = split_kind(kind) else {
            self.issue(
                path,
                "node.type_invalid",
                format!("«{kind}» no es un tipo válido (`tipo` o `tipo@versión`)."),
            );
            return;
        };
        let known: Vec<u32> = self
            .catalog
            .iter()
            .filter(|spec| spec.type_id == name)
            .map(|spec| spec.version)
            .collect();
        if known.is_empty() {
            self.issue(
                path,
                "node.unknown_type",
                format!("El componente «{name}» no existe. Buscalo con find_components."),
            );
        } else {
            self.issue(
                path,
                "node.unknown_version",
                format!("«{name}» no tiene la versión {version}; existen: {known:?}."),
            );
        }
    }

    /// Valida `params` contra el esquema del componente y revisa sus expresiones.
    fn check_params(
        &mut self,
        cache: &mut HashMap<(String, u32), Option<jsonschema::Validator>>,
        spec: &ComponentSpec,
        params: &Value,
        base: &str,
    ) {
        let empty = Value::Object(serde_json::Map::new());
        let params = if params.is_null() { &empty } else { params };
        let validator = cache
            .entry((spec.type_id.clone(), spec.version))
            .or_insert_with(|| jsonschema::validator_for(&spec.params_schema).ok());
        if let Some(validator) = validator {
            let errors: Vec<(String, String)> = validator
                .iter_errors(params)
                .map(|error| (error.instance_path().to_string(), error.to_string()))
                .collect();
            for (instance_path, message) in errors {
                if instance_path == "/event"
                    && let Some(event) = params["event"].as_str()
                    && RETIRED_EVENTS.contains(&event)
                {
                    self.issue(
                        format!("{base}/event"),
                        "event.retired",
                        format!(
                            "El evento «{event}» ya no existe: Boetos dejó de lanzar herramientas de terminal. Elegí otro evento o quitá este paso."
                        ),
                    );
                    continue;
                }
                self.issue(
                    format!("{base}{instance_path}"),
                    "params.invalid",
                    format!("{}: {message}", spec.type_id),
                );
            }
        }
        // Compilar expresiones y plantillas; las referencias se revisan después.
        for (pointer, dotted, text, is_expr) in expression_sites(spec, params) {
            let outcome = if is_expr {
                self.expr.check_expression(&text)
            } else {
                self.expr.check_template(&text)
            };
            if let Err(ExprError(message)) = outcome {
                self.issue(
                    format!("{base}{pointer}"),
                    if is_expr {
                        "expr.invalid"
                    } else {
                        "template.invalid"
                    },
                    format!("`{dotted}` no compila: {message}"),
                );
            }
        }
    }

    fn check_node_options(&mut self, position: usize, node: &crate::model::Node) {
        let base = format!("/nodes/{position}");
        if let Some(timeout) = &node.timeout
            && !is_duration(timeout)
        {
            self.issue(
                format!("{base}/timeout"),
                "node.timeout_invalid",
                "Usá una duración como `30s`, `5m` o `1h`.",
            );
        }
        if let Some(retry) = &node.retry {
            if !(1..=10).contains(&retry.max) {
                self.issue(
                    format!("{base}/retry/max"),
                    "node.retry_invalid",
                    "Los intentos van de 1 a 10.",
                );
            }
            if let Some(initial) = &retry.initial
                && !is_duration(initial)
            {
                self.issue(
                    format!("{base}/retry/initial"),
                    "node.retry_invalid",
                    "Usá una duración como `5s`.",
                );
            }
        }
    }

    // --- Aristas y grafo ------------------------------------------------------

    fn edges(&mut self) {
        let def = self.def;
        for position in 0..def.nodes.len() {
            self.graph.add_node(position);
        }
        let mut seen = BTreeSet::new();
        for (position, edge) in def.edges.iter().enumerate() {
            let base = format!("/edges/{position}");
            let from = self.index.get(edge.from.as_str()).copied();
            let to = self.index.get(edge.to.as_str()).copied();
            if from.is_none() {
                self.issue(
                    format!("{base}/from"),
                    "edge.unknown_node",
                    format!("No hay un nodo «{}».", edge.from),
                );
            }
            if to.is_none() {
                self.issue(
                    format!("{base}/to"),
                    "edge.unknown_node",
                    format!("No hay un nodo «{}».", edge.to),
                );
            }
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            if from == to {
                self.issue(
                    &base,
                    "edge.self_loop",
                    format!("«{}» no puede conectarse consigo mismo.", edge.from),
                );
                continue;
            }
            if let Some(spec) = self.specs[from] {
                let ports = spec.output_ports(&def.nodes[from].params);
                match &edge.port {
                    Some(port) if !ports.contains(port) => self.issue(
                        format!("{base}/port"),
                        "edge.unknown_port",
                        format!(
                            "«{}» no tiene el puerto «{port}»; tiene: {}.",
                            edge.from,
                            ports.join(", ")
                        ),
                    ),
                    None if ports.len() > 1 => self.issue(
                        format!("{base}/port"),
                        "edge.port_required",
                        format!(
                            "«{}» tiene varios puertos ({}); indicá cuál.",
                            edge.from,
                            ports.join(", ")
                        ),
                    ),
                    _ => {}
                }
            }
            if edge.when == EdgeWhen::Error && def.nodes[from].on_error != OnError::Route {
                self.issue(
                    format!("{base}/when"),
                    "edge.error_without_route",
                    format!(
                        "«{}» no tiene `on_error: route`, así que esta arista nunca se recorre.",
                        edge.from
                    ),
                );
            }
            if !seen.insert((from, to, edge.port.clone(), edge.when)) {
                self.issue(&base, "edge.duplicate", "Esta arista está repetida.");
                continue;
            }
            self.graph
                .add_edge(NodeIndex::new(from), NodeIndex::new(to), ());
        }
        for (position, node) in def.nodes.iter().enumerate() {
            if node.on_error == OnError::Route
                && !def
                    .edges
                    .iter()
                    .any(|edge| edge.from == node.id && edge.when == EdgeWhen::Error)
            {
                self.issue(
                    format!("/nodes/{position}/on_error"),
                    "node.route_without_error_edge",
                    format!(
                        "«{}» usa `on_error: route` pero no tiene ninguna arista `when: error`.",
                        node.id
                    ),
                );
            }
        }
    }

    /// Ciclos, antecesores y cuerpos de bucle.
    fn graph(&mut self) {
        let def = self.def;
        let cyclic: Vec<Vec<usize>> = tarjan_scc(&self.graph)
            .into_iter()
            .filter(|group| group.len() > 1)
            .map(|group| group.into_iter().map(NodeIndex::index).collect())
            .collect();
        for group in &cyclic {
            let names: Vec<&str> = group.iter().map(|i| def.nodes[*i].id.as_str()).collect();
            self.issue(
                "/edges",
                "graph.cycle",
                format!(
                    "Los nodos {} forman un ciclo. El grafo es acíclico: para repetir usá `flow.for_each` o `flow.while`.",
                    names.join(", ")
                ),
            );
        }
        if !cyclic.is_empty() {
            return;
        }
        for position in 0..def.nodes.len() {
            self.ancestors[position] = reach(&self.graph, position, Direction::Incoming, |_| true);
        }
        for (position, node) in def.nodes.iter().enumerate() {
            let Some(spec) = self.specs[position] else {
                continue;
            };
            let body_ports = spec.body_ports();
            if body_ports.is_empty() {
                continue;
            }
            let (body, empty, shared) = {
                let edges_of = |ports: &[&str], inside: bool| -> BTreeSet<usize> {
                    let mut found = BTreeSet::new();
                    for edge in def.edges.iter().filter(|e| e.from == node.id) {
                        let on_body = edge.port.as_deref().is_some_and(|p| ports.contains(&p));
                        if on_body == inside
                            && let Some(target) = self.index.get(edge.to.as_str())
                        {
                            found.insert(*target);
                            found
                                .extend(reach(&self.graph, *target, Direction::Outgoing, |_| true));
                        }
                    }
                    found
                };
                let body = edges_of(body_ports, true);
                let after = edges_of(body_ports, false);
                let mut shared = body.intersection(&after).next().copied();
                if shared.is_none() && body_ports.len() > 1 {
                    // `try` y `catch` tampoco pueden compartir nodos.
                    let tried = edges_of(&body_ports[..1], true);
                    let caught = edges_of(&body_ports[1..], true);
                    shared = tried.intersection(&caught).next().copied();
                }
                let empty = edges_of(&body_ports[..1], true).is_empty();
                (body, empty, shared)
            };
            let first = body_ports[0];
            if empty {
                self.issue(
                    format!("/nodes/{position}"),
                    "loop.empty_body",
                    format!("«{}» no tiene nada conectado al puerto «{first}».", node.id),
                );
            }
            if let Some(shared) = shared {
                self.issue(
                    format!("/nodes/{position}"),
                    "loop.body_escapes",
                    format!(
                        "Los cuerpos de «{}» y lo que le sigue comparten el nodo «{}»: separá las ramas.",
                        node.id, def.nodes[shared].id
                    ),
                );
            }
            if spec.is_loop() {
                for member in body {
                    self.in_loop[member] = true;
                }
            }
        }
    }
    // --- Referencias entre datos ----------------------------------------------

    fn references(&mut self) {
        let def = self.def;
        let empty = Value::Object(serde_json::Map::new());
        for (position, node) in def.nodes.iter().enumerate() {
            let Some(spec) = self.specs[position] else {
                continue;
            };
            let params = if node.params.is_null() {
                &empty
            } else {
                &node.params
            };
            let mut paths = BTreeSet::new();
            for (_, _, text, is_expr) in expression_sites(spec, params) {
                let found = if is_expr {
                    self.expr.check_expression(&text)
                } else {
                    self.expr.check_template(&text)
                };
                paths.extend(found.unwrap_or_default());
            }
            let scope = Scope {
                allowed: self.ancestors[position].clone(),
                in_loop: self.in_loop[position],
                label: format!("/nodes/{position}/params"),
                node_id: node.id.clone(),
            };
            self.check_paths(&paths, &scope);
        }
    }

    fn check_paths(&mut self, paths: &BTreeSet<String>, scope: &Scope) {
        for path in paths {
            let mut parts = path.split('.');
            let root = parts.next().unwrap_or_default();
            let second = parts.next();
            if GLOBALS.contains(&root) {
                continue;
            }
            if !ROOTS.contains(&root) {
                self.issue(
                    &scope.label,
                    "expr.unknown_variable",
                    format!(
                        "«{path}» no existe. Las variables son: {}.",
                        ROOTS.join(", ")
                    ),
                );
                continue;
            }
            match (root, second) {
                ("nodes", Some(id)) => match self.index.get(id).copied() {
                    None => self.issue(
                        &scope.label,
                        "expr.unknown_node",
                        format!("«{path}» apunta a un nodo que no existe ({id})."),
                    ),
                    Some(target) if !scope.allowed.contains(&target) => self.issue(
                        &scope.label,
                        "expr.not_upstream",
                        format!(
                            "«{}» lee «{path}», pero «{id}» no corre antes: conectalo hacia «{}».",
                            scope.node_id, scope.node_id
                        ),
                    ),
                    Some(_) => {}
                },
                ("nodes", None) => self.issue(
                    &scope.label,
                    "expr.unknown_node",
                    "«nodes» solo se usa como `nodes.<id>.output`.",
                ),
                ("loop", _) if !scope.in_loop => self.issue(
                    &scope.label,
                    "expr.loop_outside_loop",
                    format!("«{path}» solo existe dentro del cuerpo de un `flow.for_each` o `flow.while`."),
                ),
                ("inputs", Some(name)) if !self.declares_input(name) => self.issue(
                    &scope.label,
                    "expr.unknown_input",
                    format!("«{path}»: el workflow no declara la entrada «{name}» en `inputs`."),
                ),
                ("vars", Some(name)) if !self.var_names.contains(name) => self.issue(
                    &scope.label,
                    "expr.unknown_variable",
                    format!("«{path}»: ningún `var.set` define «{name}»."),
                ),
                _ => {}
            }
        }
    }

    fn declares_input(&self, name: &str) -> bool {
        let inputs = &self.def.inputs;
        inputs.pointer(&format!("/properties/{name}")).is_some()
            || inputs.get("additionalProperties") == Some(&Value::Bool(true))
    }

    // --- Disparadores ---------------------------------------------------------

    fn triggers(&mut self) {
        let def = self.def;
        let mut validators = HashMap::new();
        for (position, trigger) in def.triggers.iter().enumerate() {
            let base = format!("/triggers/{position}");
            let Some(spec) = self.catalog.resolve(&trigger.kind) else {
                self.unknown_type(&format!("{base}/type"), &trigger.kind);
                continue;
            };
            if spec.category != Category::Trigger {
                self.issue(
                    format!("{base}/type"),
                    "trigger.not_a_trigger",
                    format!("«{}» no es un disparador: va en `nodes`.", spec.type_id),
                );
                continue;
            }
            self.check_params(
                &mut validators,
                spec,
                &trigger.params,
                &format!("{base}/params"),
            );
            let params = &trigger.params;
            if spec.type_id == "trigger.hook" {
                let needs_workflow = matches!(
                    params.get("event").and_then(Value::as_str),
                    Some("workflow_finished" | "workflow_failed")
                );
                if needs_workflow && params.get("workflow").is_none() {
                    self.issue(
                        format!("{base}/params/workflow"),
                        "trigger.workflow_required",
                        "Con `workflow_finished` o `workflow_failed` indicá qué workflow observar.",
                    );
                }
            }
            if spec.type_id == "trigger.poll" {
                self.check_poll(position, params);
            }
            if spec.type_id == "trigger.file_watch" {
                self.check_file_watch(position, params);
            }
            if spec.type_id == "trigger.schedule" {
                self.check_cron(position, params);
            }
            if matches!(spec.type_id.as_str(), "trigger.interval" | "trigger.poll") {
                let base = format!("{base}/params/every");
                let every = params
                    .get("every")
                    .and_then(Value::as_str)
                    .and_then(crate::engine::util::parse_duration)
                    .map(|duration| duration.as_secs());
                if every.is_some_and(|seconds| seconds < MIN_TRIGGER_SECS) {
                    self.issue(
                        base,
                        "trigger.interval_too_short",
                        "El período mínimo es de 60 segundos.",
                    );
                }
            }
        }
        // Un workflow que se dispara solo no puede exigir entradas: ningún
        // disparador automático se las va a pasar.
        let automatic = def.triggers.iter().any(|trigger| {
            matches!(
                split_kind(&trigger.kind).map(|(name, _)| name),
                Some(
                    "trigger.schedule"
                        | "trigger.interval"
                        | "trigger.poll"
                        | "trigger.hook"
                        | "trigger.file_watch",
                )
            )
        });
        let required: Vec<&str> = def
            .inputs
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| {
                def.inputs
                    .pointer(&format!("/properties/{name}/default"))
                    .is_none()
            })
            .collect();
        if automatic && !required.is_empty() {
            self.issue(
                "/inputs/required",
                "trigger.inputs_required",
                format!(
                    "Este workflow se dispara solo, así que nadie le va a pasar las entradas obligatorias {}. Agregales `default` o dejalo para ejecutar a mano.",
                    required.join(", ")
                ),
            );
        }
    }

    /// Instante fijo (2023-11-14 22:13:20 UTC) con el que se mide la separación
    /// de un cron: el resultado no depende de cuándo se valida.
    const CRON_REFERENCE: u64 = 1_700_000_000;

    /// El cron debe poder leerse y no disparar más de una vez por minuto.
    fn check_cron(&mut self, position: usize, params: &Value) {
        let text = params
            .get("cron")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if text.is_empty() {
            // Faltante o vacío: ya lo señala el esquema de parámetros.
            return;
        }
        let base = format!("/triggers/{position}/params/cron");
        let Ok(schedule) = text.parse::<crate::cron::CronSchedule>() else {
            self.issue(
                base,
                "trigger.cron_invalid",
                format!("«{text}» no es un cron de 5 o 6 campos."),
            );
            return;
        };
        if schedule
            .min_gap_secs(Self::CRON_REFERENCE, 64)
            .is_some_and(|gap| gap < MIN_TRIGGER_SECS)
        {
            self.issue(
                base,
                "trigger.cron_too_frequent",
                "El cron dispara más de una vez por minuto; el mínimo es de 60 segundos entre disparos.",
            );
        }
    }

    /// La sonda debe existir y las expresiones del disparador solo pueden leer
    /// la sonda y lo que corre antes que ella.
    /// La carpeta vigilada tiene que ser absoluta, sin `..` y dentro de lo
    /// declarado en `permissions.fs`: el watcher del host corre con los
    /// permisos de la persona y no puede salirse de ahí.
    fn check_file_watch(&mut self, position: usize, params: &Value) {
        let base = format!("/triggers/{position}/params");
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let segments: Vec<&str> = path.split(['/', '\\']).collect();
        let absolute =
            path.starts_with('/') || path.starts_with('\\') || path.get(1..2) == Some(":");
        let invalid_path = !path.is_empty() && (!absolute || segments.contains(&".."));
        if invalid_path {
            self.issue(
                format!("{base}/path"),
                "trigger.file_watch_path",
                format!("«{path}» no es una ruta absoluta sin «..»."),
            );
        }
        if path.is_empty() {
            return; // Lo señala el esquema de parámetros.
        }
        let norm = |raw: &str| {
            raw.replace('\\', "/")
                .trim_end_matches('/')
                .to_ascii_lowercase()
        };
        let wanted = norm(path);
        let inside = !invalid_path
            && self
                .def
                .permissions
                .fs
                .read
                .iter()
                .chain(self.def.permissions.fs.write.iter())
                .map(|root| norm(root))
                .any(|root| wanted == root || wanted.starts_with(&format!("{root}/")));
        if !inside && !invalid_path {
            self.issue(
                format!("{base}/path"),
                "trigger.file_watch_outside",
                format!(
                    "«{path}» queda fuera de las rutas declaradas en `permissions.fs`: el watcher solo puede vigilar lo declarado."
                ),
            );
        }
        if let Some(glob) = params.get("glob").and_then(Value::as_str) {
            let glob_segments: Vec<&str> = glob.split(['/', '\\']).collect();
            if glob.starts_with('/') || glob.starts_with('\\') || glob_segments.contains(&"..") {
                self.issue(
                    format!("{base}/glob"),
                    "trigger.file_watch_glob",
                    format!("El glob «{glob}» tiene que ser relativo y sin «..»."),
                );
            }
        }
    }

    fn check_poll(&mut self, position: usize, params: &Value) {
        let base = format!("/triggers/{position}/params");
        let Some(probe) = params.get("probe").and_then(Value::as_str) else {
            return;
        };
        let Some(probe_index) = self.index.get(probe).copied() else {
            self.issue(
                format!("{base}/probe"),
                "trigger.probe_unknown_node",
                format!("La sonda «{probe}» no es un nodo del workflow."),
            );
            return;
        };
        let mut allowed = self.ancestors[probe_index].clone();
        allowed.insert(probe_index);
        // La medición no deja historial: la sonda y lo que corre antes solo
        // pueden leer. Un efecto ahí pasaría sin dejar rastro.
        if let Some(member) = allowed.iter().find_map(|&member| {
            let spec = self.specs[member]?;
            (spec.is_control() || spec.risk != crate::catalog::Risk::Read).then_some(member)
        }) {
            self.issue(
                format!("{base}/probe"),
                "trigger.probe_not_readonly",
                format!(
                    "«{}» corre antes que la sonda y no puede medir: la sonda y lo que la precede solo admiten pasos de lectura, sin efectos ni control de flujo.",
                    self.def.nodes[member].id
                ),
            );
        }
        // La sonda tiene que llevar a algún paso: si no, el disparo no hace nada.
        let leads_somewhere = self.def.edges.iter().any(|edge| {
            edge.from == probe
                && self
                    .index
                    .get(edge.to.as_str())
                    .is_some_and(|target| !allowed.contains(target))
        });
        if !leads_somewhere {
            self.issue(
                format!("{base}/probe"),
                "trigger.probe_dead_end",
                "La sonda no lleva a ningún paso: conectala con lo que debe correr cuando hay un cambio.",
            );
        }
        let Some(spec) = self.catalog.resolve(&self.def.triggers[position].kind) else {
            return;
        };
        let mut paths = BTreeSet::new();
        for (_, _, text, is_expr) in expression_sites(spec, params) {
            let found = if is_expr {
                self.expr.check_expression(&text)
            } else {
                self.expr.check_template(&text)
            };
            paths.extend(found.unwrap_or_default());
        }
        let scope = Scope {
            allowed,
            in_loop: false,
            label: base,
            node_id: format!("trigger {}", self.def.triggers[position].id),
        };
        self.check_paths(&paths, &scope);
    }

    // --- Permisos y concurrencia ----------------------------------------------

    fn permissions(&mut self) {
        let def = self.def;
        let permissions = &def.permissions;
        for (position, entry) in permissions.mcp.iter().enumerate() {
            let valid = entry.split_once(':').is_some_and(|(server, tool)| {
                !server.is_empty() && !tool.is_empty() && !tool.contains(':')
            });
            if !valid {
                self.issue(
                    format!("/permissions/mcp/{position}"),
                    "permissions.mcp_format",
                    format!("«{entry}» debe ser `servidor:herramienta`."),
                );
            }
        }
        for (position, entry) in permissions.net.iter().enumerate() {
            if entry.is_empty() || entry.contains("://") || entry.contains('/') {
                self.issue(
                    format!("/permissions/net/{position}"),
                    "permissions.net_format",
                    format!(
                        "«{entry}» debe ser un dominio sin esquema ni ruta (`api.ejemplo.com`)."
                    ),
                );
            }
        }
        for (position, entry) in permissions.apps.iter().enumerate() {
            let absolute = entry.starts_with('/')
                || matches!(entry.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
            if !absolute || entry.split(['/', '\\']).any(|part| part == "..") {
                self.issue(
                    format!("/permissions/apps/{position}"),
                    "permissions.app_path",
                    format!("«{entry}» tiene que ser la ruta absoluta de un programa, sin «..»."),
                );
            }
        }
        for (kind, list) in [
            ("read", &permissions.fs.read),
            ("write", &permissions.fs.write),
        ] {
            for (position, entry) in list.iter().enumerate() {
                if entry.trim().is_empty() || entry.split(['/', '\\']).any(|part| part == "..") {
                    self.issue(
                        format!("/permissions/fs/{kind}/{position}"),
                        "permissions.fs_path",
                        format!(
                            "«{entry}» no es una ruta válida: no puede estar vacía ni usar «..»."
                        ),
                    );
                }
            }
        }
        for (position, node) in def.nodes.iter().enumerate() {
            let Some(spec) = self.specs[position] else {
                continue;
            };
            for need in &spec.needs {
                let (granted, path, what) = match need {
                    PermissionNeed::Llm => (
                        permissions.llm.max_tokens_per_run > 0,
                        "/permissions/llm/max_tokens_per_run",
                        "un tope de tokens mayor que 0 en `permissions.llm.max_tokens_per_run`",
                    ),
                    PermissionNeed::Fs => (
                        !permissions.fs.read.is_empty() || !permissions.fs.write.is_empty(),
                        "/permissions/fs",
                        "rutas en `permissions.fs`",
                    ),
                    PermissionNeed::Net => (
                        !permissions.net.is_empty(),
                        "/permissions/net",
                        "dominios en `permissions.net`",
                    ),
                    PermissionNeed::ClipboardRead => (
                        permissions.clipboard.read,
                        "/permissions/clipboard/read",
                        "`permissions.clipboard.read`",
                    ),
                    PermissionNeed::ClipboardWrite => (
                        permissions.clipboard.write,
                        "/permissions/clipboard/write",
                        "`permissions.clipboard.write`",
                    ),
                    PermissionNeed::Apps => (
                        !permissions.apps.is_empty(),
                        "/permissions/apps",
                        "programas en `permissions.apps`",
                    ),
                    PermissionNeed::McpResources => (
                        !permissions.mcp_resources.is_empty(),
                        "/permissions/mcp_resources",
                        "recursos `servidor:uri` en `permissions.mcp_resources`",
                    ),
                    PermissionNeed::Mcp => (
                        !permissions.mcp.is_empty(),
                        "/permissions/mcp",
                        "pares en `permissions.mcp`",
                    ),
                };
                if !granted {
                    self.issue(
                        path,
                        "permissions.missing",
                        format!("«{}» ({}) necesita {what}.", node.id, spec.type_id),
                    );
                }
            }
            if spec.type_id == "mcp.read_resource" {
                let param = |name: &str| {
                    node.params
                        .get(name)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                };
                let (server, uri) = (param("server"), param("uri"));
                if [server, uri]
                    .iter()
                    .any(|value| value.contains("{{") || value.contains("{%"))
                {
                    self.issue(
                        format!("/nodes/{position}/params"),
                        "mcp.not_fixed",
                        format!(
                            "«{}»: servidor y URI son fijos; no pueden venir de una expresión.",
                            node.id
                        ),
                    );
                } else if !server.is_empty()
                    && !uri.is_empty()
                    && !permissions
                        .mcp_resources
                        .iter()
                        .any(|entry| *entry == format!("{server}:{uri}"))
                {
                    self.issue(
                        "/permissions/mcp_resources",
                        "permissions.mcp_missing",
                        format!(
                            "«{}» lee «{server}:{uri}», que falta en `permissions.mcp_resources`.",
                            node.id
                        ),
                    );
                }
            }
            if spec.type_id == "app.open" {
                let app = node
                    .params
                    .get("app")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                if app.contains("{{") || app.contains("{%") {
                    self.issue(
                        format!("/nodes/{position}/params/app"),
                        "app.not_fixed",
                        format!(
                            "«{}»: el programa es fijo; no puede venir de una expresión.",
                            node.id
                        ),
                    );
                } else if !app.is_empty() && !permissions.apps.iter().any(|entry| entry == app) {
                    self.issue(
                        "/permissions/apps",
                        "permissions.app_missing",
                        format!(
                            "«{}» abre «{app}», que falta en `permissions.apps`.",
                            node.id
                        ),
                    );
                }
            }
            if matches!(spec.type_id.as_str(), "mcp.call" | "mcp.query") {
                let param = |name: &str| {
                    node.params
                        .get(name)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                };
                let server = param("server");
                let tool = param("tool");
                if server.contains("{{")
                    || server.contains("{%")
                    || tool.contains("{{")
                    || tool.contains("{%")
                {
                    self.issue(
                        format!("/nodes/{position}/params"),
                        "mcp.not_fixed",
                        format!(
                            "«{}»: servidor y herramienta son fijos; no pueden venir de una expresión.",
                            node.id
                        ),
                    );
                } else if !server.is_empty()
                    && !tool.is_empty()
                    && !permissions
                        .mcp
                        .iter()
                        .any(|entry| *entry == format!("{server}:{tool}"))
                {
                    self.issue(
                        "/permissions/mcp",
                        "permissions.mcp_missing",
                        format!(
                            "«{}» usa «{server}:{tool}», que falta en `permissions.mcp`.",
                            node.id
                        ),
                    );
                }
            }
        }
    }

    fn concurrency(&mut self) {
        let concurrency = &self.def.concurrency;
        let restart = concurrency.mode == ConcurrencyMode::Restart;
        for (position, node) in self.def.nodes.iter().enumerate() {
            if !restart && node.kind.split('@').next() == Some("flow.debounce") {
                self.issues.push(Issue {
                    path: format!("/nodes/{position}"),
                    code: "debounce.needs_restart".into(),
                    message: format!(
                        "«{}»: `flow.debounce` necesita `concurrency.mode` = `restart`.",
                        node.id
                    ),
                });
            }
        }
        if !(1..=50).contains(&concurrency.max) {
            self.issue(
                "/concurrency/max",
                "concurrency.max_invalid",
                "El máximo va de 1 a 50.",
            );
        } else if matches!(
            concurrency.mode,
            crate::model::ConcurrencyMode::Single | crate::model::ConcurrencyMode::Restart
        ) && concurrency.max != 1
        {
            self.issue(
                "/concurrency/max",
                "concurrency.max_ignored",
                "Con `single` o `restart` el máximo es 1; usá `queued` o `parallel` para más.",
            );
        }
    }
}

/// Qué puede leer una expresión: antecesores, si hay bucle y de dónde viene.
struct Scope {
    allowed: BTreeSet<usize>,
    in_loop: bool,
    label: String,
    node_id: String,
}

/// Nodos alcanzables desde `start` (sin incluirlo) en la dirección dada.
fn reach(
    graph: &DiGraph<usize, ()>,
    start: usize,
    direction: Direction,
    follow: impl Fn(NodeIndex) -> bool,
) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let mut pending = vec![NodeIndex::new(start)];
    while let Some(current) = pending.pop() {
        for edge in graph.edges_directed(current, direction) {
            let next = match direction {
                Direction::Outgoing => edge.target(),
                Direction::Incoming => edge.source(),
            };
            if follow(next) && found.insert(next.index()) {
                pending.push(next);
            }
        }
    }
    found
}

/// Textos de `params` que hay que compilar: `(puntero, ruta con puntos,
/// texto, ¿es expresión?)`. Los de `expression_params` son expresiones; el
/// resto, plantillas solo si contienen `{{` o `{%`.
pub(crate) fn expression_sites(
    spec: &ComponentSpec,
    params: &Value,
) -> Vec<(String, String, String, bool)> {
    let mut sites = Vec::new();
    walk(
        params,
        String::new(),
        String::new(),
        &mut |pointer, dotted, text| {
            if spec.expression_params.iter().any(|path| path == dotted) {
                sites.push((pointer.to_owned(), dotted.to_owned(), text.to_owned(), true));
            } else if is_template(text) {
                sites.push((
                    pointer.to_owned(),
                    dotted.to_owned(),
                    text.to_owned(),
                    false,
                ));
            }
        },
    );
    sites
}

fn walk(value: &Value, pointer: String, dotted: String, visit: &mut impl FnMut(&str, &str, &str)) {
    match value {
        Value::String(text) => visit(&pointer, &dotted, text),
        Value::Object(map) => {
            for (key, child) in map {
                let next = if dotted.is_empty() {
                    key.clone()
                } else {
                    format!("{dotted}.{key}")
                };
                walk(child, format!("{pointer}/{key}"), next, visit);
            }
        }
        Value::Array(items) => {
            for (position, child) in items.iter().enumerate() {
                walk(
                    child,
                    format!("{pointer}/{position}"),
                    dotted.clone(),
                    visit,
                );
            }
        }
        _ => {}
    }
}

/// `30s`, `5m`, `1h`, `2d` o `500ms`.
fn is_duration(text: &str) -> bool {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && matches!(&text[digits..], "ms" | "s" | "m" | "h" | "d")
}

//! Recorrido del grafo: orden, ramas, cuerpos (bucles y `try`), reintentos,
//! plazos, ejecución en seco y reutilización de pasos.
//!
//! El orden topológico asegura que las uniones reciban las ramas alcanzables.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures_util::{StreamExt, future::BoxFuture, stream};
use serde_json::{Map, Value, json};
use tokio::{
    sync::oneshot,
    time::{Instant, sleep, timeout},
};
use tokio_util::sync::CancellationToken;

use super::{
    Inner,
    human::{self, RunClock},
    nodes::{self, Done, Env},
    now_secs,
    store::{RunState, StepRecord, StepState},
    util,
};
use crate::{
    catalog::{Category, ComponentSpec, Risk},
    model::{Backoff, Edge, EdgeWhen, OnError, Workflow},
    repository::WorkflowStatus,
    validate::validate,
};

/// Profundidad máxima de sub-workflows.
const MAX_DEPTH: u32 = 5;

/// Por qué se corta un run (o un cuerpo).
pub(crate) enum Abort {
    Failed(String),
    Infrastructure(String),
    Cancelled,
    TimedOut,
    /// `flow.stop`: termina el run (o el sub-workflow) a propósito.
    Stop {
        ok: bool,
        message: Option<String>,
        output: Value,
    },
}

/// Lo que comparten todos los niveles de un run.
pub(crate) struct RunShared {
    pub run_id: String,
    pub cancel: CancellationToken,
    pub clock: RunClock,
    /// Serializa el paso del run entre `running` y `waiting_for_human`.
    pub state_lock: tokio::sync::Mutex<()>,
    /// Desde cuándo esperaba cada pausa antes de un reinicio (segundos Unix).
    pub waiting_since: HashMap<String, u64>,
    /// Cupo simultáneo del planificador que el run cede mientras espera a la persona; `None`
    /// si no ocupa ninguno.
    pub parked: Option<Parked>,
    pub workflow_id: String,
    pub token_budget: u64,
    pub seq: AtomicU32,
    pub step_budget: AtomicU32,
    pub dry: bool,
    pub pinned: BTreeMap<String, Value>,
    /// Nodo del grafo principal tras el cual el run termina con éxito.
    pub until: Option<String>,
    pub reuse: HashMap<String, StepRecord>,
    pub trace: TraceMode,
}

/// Cuenta un run detenido en una pausa. Al soltarse descuenta lo suyo: cancelar un run en pausa
/// abandona el recorrido sin pasar por `unpark`.
pub(crate) struct Parked {
    total: Arc<AtomicUsize>,
    counted: AtomicBool,
}

impl Parked {
    pub fn new(total: Arc<AtomicUsize>) -> Self {
        Self {
            total,
            counted: AtomicBool::new(false),
        }
    }

    fn set(&self, waiting: bool) {
        if self.counted.swap(waiting, Ordering::Relaxed) == waiting {
            return;
        }
        if waiting {
            self.total.fetch_add(1, Ordering::Relaxed);
        } else {
            self.total.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Drop for Parked {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Qué pasa con los pasos que registra el recorrido.
pub(crate) enum TraceMode {
    /// Van al historial del run.
    History,
    /// Medición de una sonda: se juntan en memoria para sembrar el run que
    /// dispare. Nada se persiste y ningún paso puede tener efectos.
    Measure(Arc<Mutex<Vec<StepRecord>>>),
}

/// Un nodo que ya corrió durante la medición de la sonda.
#[derive(Clone, Debug)]
pub(crate) struct Seeded {
    pub output: Value,
    pub ports: Vec<String>,
    pub input: Value,
    pub started_at: u64,
}

/// Resultado de medir una sonda: lo que produjeron la sonda y lo que corre
/// antes que ella, y el contexto con que se evaluó la detección de cambio.
#[derive(Clone, Debug, Default)]
pub(crate) struct Probe {
    pub nodes: BTreeMap<String, Seeded>,
    pub scope: Value,
}

impl Probe {
    /// Lo que se guarda en `trigger.probe` del run, para poder reintentarlo sin
    /// volver a medir.
    pub fn outputs(&self) -> Value {
        Value::Object(
            self.nodes
                .iter()
                .map(|(id, seeded)| (id.clone(), seeded.output.clone()))
                .collect(),
        )
    }

    /// Reconstruye la siembra desde `trigger.probe`.
    pub fn from_outputs(outputs: &Value) -> Option<Self> {
        Some(Self {
            nodes: outputs
                .as_object()?
                .iter()
                .map(|(id, output)| {
                    (
                        id.clone(),
                        Seeded {
                            output: output.clone(),
                            ports: Vec::new(),
                            input: Value::Null,
                            started_at: 0,
                        },
                    )
                })
                .collect(),
            scope: Value::Null,
        })
    }
}

/// Mide una sonda: corre `probe_id` y todo lo que corre antes que ella, sin
/// dejar historial ni admitir efectos. `inputs` son los del workflow.
///
/// # Errores
/// Texto para la persona si la sonda no llegó a medir.
pub(crate) async fn probe(
    inner: &Arc<Inner>,
    def: &Workflow,
    probe_id: &str,
    inputs: Value,
) -> Result<Probe, String> {
    let state = inner
        .runs
        .state_all(&def.id)
        .await
        .map_err(|error| format!("no se pudo leer el estado: {error}"))?;
    let measured = Arc::new(Mutex::new(Vec::new()));
    let shared = RunShared {
        run_id: String::new(),
        cancel: CancellationToken::new(),
        clock: RunClock::new(Instant::now() + inner.limits.node_timeout),
        state_lock: tokio::sync::Mutex::new(()),
        waiting_since: HashMap::new(),
        parked: None,
        workflow_id: def.id.clone(),
        token_budget: 0,
        seq: AtomicU32::new(0),
        step_budget: AtomicU32::new(inner.limits.max_steps),
        dry: false,
        pinned: BTreeMap::new(),
        until: None,
        reuse: HashMap::new(),
        trace: TraceMode::Measure(Arc::clone(&measured)),
    };
    let mut ctx = Ctx {
        inputs,
        trigger: json!({"kind": "poll"}),
        nodes: Map::new(),
        vars: Map::new(),
        state,
        loop_ctx: Value::Null,
        last: Value::Null,
    };
    let walker = Walker::new(inner, &shared, def, Vec::new());
    let Some(&target) = walker.index.get(probe_id) else {
        return Err(format!("la sonda «{probe_id}» no es un nodo del workflow"));
    };
    let upstream = walker.upstream_of(target);
    let entries = upstream
        .iter()
        .copied()
        .filter(|&node| walker.incoming[node] == 0)
        .collect::<Vec<_>>();
    walker
        .walk(&upstream, &entries, "", &mut ctx)
        .await
        .map_err(|abort| match abort {
            Abort::Failed(message) | Abort::Infrastructure(message) => message,
            Abort::Cancelled => "la medición se canceló".into(),
            Abort::TimedOut => "la sonda superó su plazo sin terminar".into(),
            Abort::Stop { .. } => "la sonda terminó con un `flow.stop`".into(),
        })?;
    let records = measured
        .lock()
        .map_err(|_| "medición inconsistente".to_owned())?;
    let nodes: BTreeMap<String, Seeded> = records
        .iter()
        .filter(|step| step.path == step.node_id && step.state == StepState::Completed)
        .map(|step| {
            (
                step.node_id.clone(),
                Seeded {
                    output: step.output.clone(),
                    ports: step.ports.clone(),
                    input: step.input.clone(),
                    started_at: step.started_at,
                },
            )
        })
        .collect();
    if !nodes.contains_key(probe_id) {
        return Err(format!("la sonda «{probe_id}» no llegó a medir"));
    }
    Ok(Probe {
        nodes,
        scope: ctx.scope(),
    })
}

/// Datos que ven las expresiones y los nodos.
#[derive(Clone)]
pub(super) struct Ctx {
    pub inputs: Value,
    pub trigger: Value,
    pub nodes: Map<String, Value>,
    pub vars: Map<String, Value>,
    pub state: BTreeMap<String, Value>,
    pub loop_ctx: Value,
    /// Salida del último nodo que corrió (resultado de una iteración).
    pub last: Value,
}

impl Ctx {
    fn scope(&self) -> Value {
        json!({
            "inputs": self.inputs,
            "trigger": self.trigger,
            "nodes": self.nodes,
            "vars": self.vars,
            "state": self.state,
            "loop": self.loop_ctx,
        })
    }
}

/// Qué hizo un nodo, para decidir qué aristas se toman.
struct Flow {
    ran: bool,
    ok: bool,
    /// `None`: cualquier puerto.
    ports: Option<Vec<String>>,
}

impl Flow {
    fn skipped() -> Self {
        Self {
            ran: false,
            ok: false,
            ports: None,
        }
    }

    fn takes(&self, edge: &Edge) -> bool {
        if !self.ran {
            return false;
        }
        let port_ok = match (&edge.port, &self.ports) {
            (Some(port), Some(ports)) => ports.contains(port),
            _ => true,
        };
        match edge.when {
            EdgeWhen::Success => self.ok && port_ok,
            EdgeWhen::Error => !self.ok,
            EdgeWhen::Always => !self.ok || port_ok,
        }
    }
}

/// Saca la pausa del registro aunque el futuro se descarte (cancelación).
struct OpenPause<'a> {
    inner: &'a Arc<Inner>,
    key: (String, String),
}

impl Drop for OpenPause<'_> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.inner.pending.lock() {
            pending.remove(&self.key);
        }
    }
}

/// Resultado de un nodo: salida y puertos, o un error para el historial.
enum Outcome {
    Ok {
        output: Value,
        ports: Vec<String>,
        note: Option<String>,
    },
    Err(String),
}

fn ports_of(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Corre un workflow (o un sub-workflow) y devuelve su resultado.
///
/// El resultado es el valor de un `flow.stop` si lo hubo; si no, la salida del
/// último nodo que corrió. Un `flow.stop` con error se devuelve como fallo.
/// `seed` son las salidas ya medidas de una sonda (solo en la raíz).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_body(
    inner: &Arc<Inner>,
    shared: &RunShared,
    def: Arc<Workflow>,
    inputs: Value,
    trigger: Value,
    ancestors: Vec<String>,
    prefix: String,
    seed: Option<Probe>,
) -> Result<Value, Abort> {
    let state = inner
        .runs
        .state_all(&def.id)
        .await
        .map_err(|error| Abort::Failed(format!("no se pudo leer el estado: {error}")))?;
    let mut ctx = Ctx {
        inputs,
        trigger,
        nodes: Map::new(),
        vars: Map::new(),
        state,
        loop_ctx: Value::Null,
        last: Value::Null,
    };
    let mut walker = Walker::new(inner, shared, &def, ancestors);
    if let Some(probe) = &seed {
        walker.plant(probe);
        // Cada nodo medido aparece una sola vez, como reutilizado.
        let planted: Vec<(usize, &Seeded)> = probe
            .nodes
            .iter()
            .filter_map(|(id, seeded)| Some((*walker.index.get(id.as_str())?, seeded)))
            .collect();
        for (position, seeded) in planted {
            let node = &walker.def.nodes[position];
            walker
                .record(Rec {
                    path: &node.id,
                    node_id: &node.id,
                    node_type: &node.kind,
                    attempt: 1,
                    state: StepState::Reused,
                    input: seeded.input.clone(),
                    output: seeded.output.clone(),
                    error: None,
                    ports: seeded.ports.clone(),
                    started_at: seeded.started_at,
                    started: Instant::now(),
                    tokens: 0,
                    untrusted: false,
                    note: Some("medido por el sondeo antes de disparar".into()),
                })
                .await?;
            ctx.nodes
                .insert(node.id.clone(), json!({"output": seeded.output.clone()}));
        }
    }
    let entries = walker.roots();
    let main = walker.main.clone();
    let output = match walker.walk(&main, &entries, &prefix, &mut ctx).await {
        Ok(_) => Ok(ctx.last),
        Err(Abort::Stop {
            ok: true, output, ..
        }) => Ok(output),
        Err(Abort::Stop {
            ok: false, message, ..
        }) => Err(Abort::Failed(
            message.unwrap_or_else(|| "terminó con error".into()),
        )),
        Err(other) => Err(other),
    }?;
    if let Some(schema) = def.outputs.as_object().filter(|schema| !schema.is_empty()) {
        let validator = jsonschema::validator_for(&Value::Object(schema.clone()))
            .map_err(|error| Abort::Failed(format!("esquema de salida inválido: {error}")))?;
        if let Err(error) = validator.validate(&output) {
            return Err(Abort::Failed(format!(
                "la salida no cumple el esquema en {}",
                error.instance_path()
            )));
        }
    }
    Ok(output)
}

struct Walker<'a> {
    inner: &'a Arc<Inner>,
    shared: &'a RunShared,
    def: &'a Workflow,
    ancestors: Vec<String>,
    index: HashMap<&'a str, usize>,
    specs: Vec<Option<&'a ComponentSpec>>,
    /// Aristas que salen de cada nodo (índices en `def.edges`).
    out: Vec<Vec<usize>>,
    /// Aristas que entran a cada nodo.
    incoming: Vec<usize>,
    body_edge: Vec<bool>,
    topo: Vec<usize>,
    main: BTreeSet<usize>,
    /// Aristas que entran a cada nodo.
    preds: Vec<Vec<usize>>,
    /// Nodos que ya corrieron en la medición de la sonda.
    seed: BTreeMap<usize, Seeded>,
}

impl<'a> Walker<'a> {
    fn new(
        inner: &'a Arc<Inner>,
        shared: &'a RunShared,
        def: &'a Workflow,
        mut ancestors: Vec<String>,
    ) -> Self {
        let count = def.nodes.len();
        let index: HashMap<&str, usize> = def
            .nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (node.id.as_str(), position))
            .collect();
        let specs: Vec<Option<&ComponentSpec>> = def
            .nodes
            .iter()
            .map(|node| inner.catalog.resolve(&node.kind))
            .collect();
        let mut out = vec![Vec::new(); count];
        let mut incoming = vec![0usize; count];
        let mut preds = vec![Vec::new(); count];
        let mut body_edge = vec![false; def.edges.len()];
        for (position, edge) in def.edges.iter().enumerate() {
            let (Some(&from), Some(&to)) =
                (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
            else {
                continue;
            };
            out[from].push(position);
            preds[to].push(from);
            incoming[to] += 1;
            if let (Some(spec), Some(port)) = (specs[from], edge.port.as_deref())
                && spec.body_ports().contains(&port)
            {
                body_edge[position] = true;
            }
        }
        // Orden topológico (el validador garantiza que no hay ciclos).
        let mut pending = incoming.clone();
        let mut queue: Vec<usize> = (0..count).filter(|&n| pending[n] == 0).collect();
        let mut topo = Vec::with_capacity(count);
        let mut cursor = 0;
        while cursor < queue.len() {
            let node = queue[cursor];
            cursor += 1;
            topo.push(node);
            for &edge in &out[node] {
                if let Some(&to) = index.get(def.edges[edge].to.as_str()) {
                    pending[to] -= 1;
                    if pending[to] == 0 {
                        queue.push(to);
                    }
                }
            }
        }
        ancestors.push(def.id.clone());
        let mut walker = Self {
            inner,
            shared,
            def,
            ancestors,
            index,
            specs,
            out,
            incoming,
            body_edge,
            topo,
            main: BTreeSet::new(),
            preds,
            seed: BTreeMap::new(),
        };
        let mut owned = BTreeSet::new();
        for node in 0..count {
            owned.extend(walker.members(node, None));
        }
        walker.main = (0..count).filter(|n| !owned.contains(n)).collect();
        walker
    }

    /// Nodos sin aristas de entrada dentro del grafo principal.
    fn roots(&self) -> Vec<usize> {
        self.main
            .iter()
            .copied()
            .filter(|&n| self.incoming[n] == 0)
            .collect()
    }

    /// Todo lo alcanzable desde `start` (incluido).
    fn reach(&self, start: &[usize]) -> BTreeSet<usize> {
        self.travel(start, |node| {
            self.out[node]
                .iter()
                .filter_map(|&edge| self.index.get(self.def.edges[edge].to.as_str()).copied())
                .collect()
        })
    }

    /// `node` y todo lo que tiene que correr antes que él.
    fn upstream_of(&self, node: usize) -> BTreeSet<usize> {
        self.travel(&[node], |node| self.preds[node].clone())
    }

    fn travel(&self, start: &[usize], next: impl Fn(usize) -> Vec<usize>) -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut stack = start.to_vec();
        while let Some(node) = stack.pop() {
            if !seen.insert(node) {
                continue;
            }
            stack.extend(next(node));
        }
        seen
    }

    /// Marca los nodos de `probe` como ya corridos, para no repetir la medición.
    fn plant(&mut self, probe: &Probe) {
        for (id, seeded) in &probe.nodes {
            let Some(&position) = self.index.get(id.as_str()) else {
                continue;
            };
            let ports = if seeded.ports.is_empty() {
                self.specs[position]
                    .map(|spec| {
                        vec![
                            spec.output_ports(&Value::Null)
                                .first()
                                .cloned()
                                .unwrap_or_default(),
                        ]
                    })
                    .unwrap_or_default()
            } else {
                seeded.ports.clone()
            };
            self.seed.insert(
                position,
                Seeded {
                    ports,
                    ..seeded.clone()
                },
            );
        }
    }

    /// Primeros nodos de los cuerpos de `node` en esos puertos (`None`: todos).
    fn entries_of(&self, node: usize, ports: Option<&[&str]>) -> Vec<usize> {
        let mut found = Vec::new();
        for &edge in &self.out[node] {
            let edge = &self.def.edges[edge];
            let Some(port) = edge.port.as_deref() else {
                continue;
            };
            let wanted = match ports {
                Some(ports) => ports.contains(&port),
                None => self.specs[node].is_some_and(|spec| spec.body_ports().contains(&port)),
            };
            if wanted && let Some(&to) = self.index.get(edge.to.as_str()) {
                found.push(to);
            }
        }
        found
    }

    /// Todo lo que cuelga de los cuerpos de `node` (incluidos los cuerpos
    /// anidados).
    fn members(&self, node: usize, ports: Option<&[&str]>) -> BTreeSet<usize> {
        self.reach(&self.entries_of(node, ports))
    }

    /// Nodos que ejecuta un cuerpo: lo suyo, sin lo que pertenece a cuerpos
    /// anidados.
    fn scope_of(&self, node: usize, ports: &[&str]) -> BTreeSet<usize> {
        let mut scope = self.members(node, Some(ports));
        let nested: Vec<usize> = scope.iter().copied().collect();
        for inner_node in nested {
            for owned in self.members(inner_node, None) {
                scope.remove(&owned);
            }
        }
        scope
    }

    fn check_live(&self) -> Result<(), Abort> {
        if self.shared.cancel.is_cancelled() {
            return Err(Abort::Cancelled);
        }
        if self.shared.clock.expired() {
            return Err(Abort::TimedOut);
        }
        Ok(())
    }

    fn walk<'b>(
        &'b self,
        scope: &'b BTreeSet<usize>,
        entries: &'b [usize],
        prefix: &'b str,
        ctx: &'b mut Ctx,
    ) -> BoxFuture<'b, Result<BTreeSet<usize>, Abort>> {
        Box::pin(async move {
            let mut taken: HashMap<usize, usize> = HashMap::new();
            let mut handled = BTreeSet::new();
            let mut exits = BTreeSet::new();
            for &entry in entries {
                *taken.entry(entry).or_default() += 1;
            }
            for &node in &self.topo {
                if !scope.contains(&node) || handled.contains(&node) {
                    continue;
                }
                self.check_live()?;
                let flow = if let Some(seeded) = self.seed.get(&node) {
                    // Medido por la sonda: se propaga como corrido, sin repetirlo.
                    Flow {
                        ran: true,
                        ok: true,
                        ports: Some(seeded.ports.clone()),
                    }
                } else if taken.get(&node).copied().unwrap_or(0) > 0 {
                    let flow = self.step(node, prefix, ctx).await?;
                    // «Ejecutar hasta aquí»: solo el grafo principal (sin prefijo) y solo si el nodo corrió.
                    if flow.ran
                        && prefix.is_empty()
                        && self.shared.until.as_deref() == Some(self.def.nodes[node].id.as_str())
                    {
                        return Err(Abort::Stop {
                            ok: true,
                            message: Some("el run terminó aquí a pedido".into()),
                            output: ctx.last.clone(),
                        });
                    }
                    flow
                } else {
                    ctx.nodes.remove(&self.def.nodes[node].id);
                    self.record_skipped(node, prefix).await?;
                    Flow::skipped()
                };
                let mut targets = Vec::new();
                for &edge_position in &self.out[node] {
                    if self.body_edge[edge_position] {
                        continue;
                    }
                    let edge = &self.def.edges[edge_position];
                    let Some(&to) = self.index.get(edge.to.as_str()) else {
                        continue;
                    };
                    if flow.takes(edge) {
                        targets.push(to);
                    }
                }
                if self.specs[node].is_some_and(|spec| spec.type_id == "flow.parallel")
                    && targets.len() > 1
                {
                    let (completed, continuation) =
                        self.parallel(node, scope, &targets, prefix, ctx).await?;
                    handled.extend(completed);
                    targets = continuation.into_iter().collect();
                }
                for to in targets {
                    if scope.contains(&to) {
                        *taken.entry(to).or_default() += 1;
                    } else {
                        exits.insert(to);
                    }
                }
            }
            Ok(exits)
        })
    }

    /// Ejecuta las regiones exclusivas de cada rama. Una convergencia o un
    /// nodo con entradas externas vuelve al recorrido común, que lo corre una vez.
    async fn parallel(
        &self,
        node: usize,
        scope: &BTreeSet<usize>,
        targets: &[usize],
        prefix: &str,
        ctx: &mut Ctx,
    ) -> Result<(BTreeSet<usize>, BTreeSet<usize>), Abort> {
        let reachable: Vec<_> = targets
            .iter()
            .map(|target| self.reach(&[*target]))
            .collect();
        let mut lanes = Vec::new();
        let mut continuation = BTreeSet::new();
        for (&target, members) in targets.iter().zip(&reachable) {
            let mut lane = BTreeSet::new();
            for &member in &self.topo {
                if !members.contains(&member)
                    || !scope.contains(&member)
                    || reachable.iter().filter(|set| set.contains(&member)).count() > 1
                    || self.specs[member].is_some_and(|spec| spec.type_id == "flow.join")
                {
                    continue;
                }
                if self
                    .def
                    .edges
                    .iter()
                    .filter(|edge| edge.to == self.def.nodes[member].id)
                    .all(|edge| {
                        let parent = self.index[edge.from.as_str()];
                        lane.contains(&parent) || (parent == node && member == target)
                    })
                {
                    lane.insert(member);
                }
            }
            if lane.contains(&target) {
                lanes.push((target, lane));
            } else {
                continuation.insert(target);
            }
        }
        let max = self.def.nodes[node].params["max_concurrency"]
            .as_u64()
            .unwrap_or(4)
            .clamp(1, 10);
        let baseline = ctx.clone();
        let mut branches = stream::iter(lanes.into_iter().map(|(entry, lane)| {
            let mut branch = baseline.clone();
            async move {
                let exits = self.walk(&lane, &[entry], prefix, &mut branch).await?;
                Ok::<_, Abort>((lane, exits, branch))
            }
        }))
        .buffered(max as usize);
        let mut completed = BTreeSet::new();
        while let Some(result) = branches.next().await {
            let (lane, exits, branch) = result?;
            completed.extend(lane);
            continuation.extend(exits);
            ctx.nodes.extend(
                branch
                    .nodes
                    .into_iter()
                    .filter(|(key, value)| baseline.nodes.get(key) != Some(value)),
            );
            ctx.vars.extend(
                branch
                    .vars
                    .into_iter()
                    .filter(|(key, value)| baseline.vars.get(key) != Some(value)),
            );
            ctx.state.extend(
                branch
                    .state
                    .into_iter()
                    .filter(|(key, value)| baseline.state.get(key) != Some(value)),
            );
            ctx.last = branch.last;
        }
        Ok((completed, continuation))
    }

    async fn record_skipped(&self, node: usize, prefix: &str) -> Result<(), Abort> {
        self.check_step_limit()?;
        let node = &self.def.nodes[node];
        let path = format!("{prefix}{}", node.id);
        self.record(Rec {
            path: &path,
            node_id: &node.id,
            node_type: &node.kind,
            attempt: 1,
            state: StepState::Skipped,
            input: Value::Null,
            output: Value::Null,
            error: None,
            ports: Vec::new(),
            started_at: now_secs(),
            started: Instant::now(),
            tokens: 0,
            untrusted: false,
            note: Some("ninguna rama llegó hasta acá".into()),
        })
        .await
    }

    /// Evalúa los parámetros de un nodo contra el contexto actual.
    fn resolve(&self, spec: &ComponentSpec, params: &Value, ctx: &Ctx) -> Result<Value, String> {
        let Value::Object(map) = params else {
            return Ok(params.clone());
        };
        let scope = ctx.scope();
        let mut out = Map::new();
        for (key, value) in map {
            let keep = matches!(key.as_str(), "schema" | "output_schema")
                || (spec.type_id == "flow.while" && key == "cond");
            let resolved = if keep {
                value.clone()
            } else if spec.expression_params.iter().any(|name| name == key) {
                match value {
                    Value::String(source) => self
                        .inner
                        .expr
                        .eval(source, &scope)
                        .map_err(|error| format!("`{key}`: {error}"))?,
                    other => other.clone(),
                }
            } else {
                let as_text =
                    spec.params_schema["properties"][key]["type"].as_str() == Some("string");
                self.template(value, &scope, as_text)
                    .map_err(|error| format!("`{key}`: {error}"))?
            };
            out.insert(key.clone(), resolved);
        }
        Ok(Value::Object(out))
    }

    fn template(&self, value: &Value, scope: &Value, as_text: bool) -> Result<Value, String> {
        match value {
            Value::String(text) if crate::expr::is_template(text) => {
                if !as_text && let Some(source) = util::single_expression(text) {
                    return self
                        .inner
                        .expr
                        .eval(source, scope)
                        .map_err(|e| e.to_string());
                }
                self.inner
                    .expr
                    .render(text, scope)
                    .map(Value::String)
                    .map_err(|e| e.to_string())
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.template(item, scope, as_text))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::Object(map) => {
                let mut out = Map::new();
                for (key, item) in map {
                    out.insert(key.clone(), self.template(item, scope, as_text)?);
                }
                Ok(Value::Object(out))
            }
            other => Ok(other.clone()),
        }
    }

    async fn record(&self, rec: Rec<'_>) -> Result<(), Abort> {
        let seq = self.shared.seq.fetch_add(1, Ordering::Relaxed);
        let step = StepRecord {
            run_id: self.shared.run_id.clone(),
            seq,
            path: rec.path.to_owned(),
            node_id: rec.node_id.to_owned(),
            node_type: rec.node_type.to_owned(),
            attempt: rec.attempt,
            state: rec.state,
            input: util::clip(&util::redact(&rec.input)),
            output: util::clip(&rec.output),
            error: rec.error,
            ports: rec.ports,
            started_at: rec.started_at,
            duration_ms: u64::try_from(rec.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            tokens: rec.tokens,
            untrusted: rec.untrusted,
            note: rec.note,
            idempotency_key: format!("{}:{}:{}", self.shared.run_id, rec.path, rec.attempt),
        };
        match &self.shared.trace {
            TraceMode::Measure(sink) => sink
                .lock()
                .map_err(|_| Abort::Infrastructure("medición inconsistente".into()))?
                .push(step),
            TraceMode::History => {
                self.inner.runs.append_step(&step).await.map_err(|error| {
                    Abort::Infrastructure(format!("no se pudo guardar el paso: {error}"))
                })?;
                self.inner.emit(&self.def.id, &self.shared.run_id);
            }
        }
        Ok(())
    }

    /// Ejecuta un nodo activado: parámetros, modos especiales, reintentos y
    /// política de error.
    async fn step(&self, node_pos: usize, prefix: &str, ctx: &mut Ctx) -> Result<Flow, Abort> {
        self.check_live()?;
        self.check_step_limit()?;
        let node = &self.def.nodes[node_pos];
        let Some(spec) = self.specs[node_pos] else {
            return Err(Abort::Failed(format!(
                "«{}»: el componente `{}` no existe",
                node.id, node.kind
            )));
        };
        // Una medición no deja historial: ningún paso con efectos puede colarse.
        if matches!(self.shared.trace, TraceMode::Measure(_))
            && (spec.is_control() || spec.risk != Risk::Read)
        {
            return Err(Abort::Failed(format!(
                "«{}»: la sonda y lo que corre antes solo pueden medir (pasos de lectura, sin efectos)",
                node.id
            )));
        }
        let path = format!("{prefix}{}", node.id);
        let started = Instant::now();
        let started_at = now_secs();
        let params = match self.resolve(spec, &node.params, ctx) {
            Ok(params) => params,
            Err(message) => {
                self.record(Rec::failed(
                    &path,
                    node,
                    1,
                    Value::Null,
                    &message,
                    started_at,
                    started,
                ))
                .await?;
                return self.apply_error_policy(node, &message, ctx);
            }
        };

        // 1. Salida fijada (solo en seco).
        if self.shared.dry
            && let Some(pinned) = self.shared.pinned.get(&node.id)
        {
            let ports = vec![
                spec.output_ports(&params)
                    .first()
                    .cloned()
                    .unwrap_or_default(),
            ];
            return self
                .complete(
                    node,
                    &path,
                    &params,
                    Outcome::Ok {
                        output: pinned.clone(),
                        ports,
                        note: Some("salida fijada".into()),
                    },
                    StepState::Simulated,
                    ctx,
                    (started_at, started, 0, false, 1),
                )
                .await;
        }

        // 2. Reutilizar un paso con efectos de un run anterior.
        let reusable = !spec.is_control() && spec.risk != Risk::Read;
        if reusable && let Some(previous) = self.shared.reuse.get(&path) {
            // Retomado tras un reinicio: el paso ya está en la traza de este run.
            if previous.run_id == self.shared.run_id && previous.input == params {
                ctx.nodes
                    .insert(node.id.clone(), json!({"output": previous.output.clone()}));
                ctx.last = previous.output.clone();
                return Ok(Flow {
                    ran: true,
                    ok: true,
                    ports: Some(previous.ports.clone()),
                });
            }
            if previous.output.get("_truncated").is_some() || previous.input != params {
                return Err(Abort::Infrastructure(format!(
                    "no se puede continuar «{path}» con parámetros distintos o una salida recortada"
                )));
            }
            if spec.type_id == "state.set"
                && let Some(key) = params["key"].as_str()
            {
                ctx.state.insert(key.to_owned(), previous.output.clone());
            }
            let outcome = Outcome::Ok {
                output: previous.output.clone(),
                ports: previous.ports.clone(),
                note: Some(format!("reutilizado del run {}", previous.run_id)),
            };
            return self
                .complete(
                    node,
                    &path,
                    &params,
                    outcome,
                    StepState::Reused,
                    ctx,
                    (started_at, started, 0, previous.untrusted, 1),
                )
                .await;
        }

        // 3. En seco, los nodos con efectos se simulan.
        if self.shared.dry
            && !spec.is_control()
            && spec.risk != Risk::Read
            && !matches!(spec.type_id.as_str(), "state.set" | "data.dedupe")
        {
            let output = if spec.type_id == "llm.call" {
                json!({"text": "[respuesta simulada]"})
            } else if spec.type_id == "mcp.read_resource" {
                json!({"text": "[recurso simulado]", "is_error": false})
            } else if spec.type_id == "clipboard.read" {
                json!({"text": "[portapapeles simulado]", "truncated": false})
            } else if spec.category == Category::Human {
                human::simulated(&spec.type_id, &params)
            } else {
                Value::Null
            };
            let ports = vec![
                spec.output_ports(&params)
                    .first()
                    .cloned()
                    .unwrap_or_default(),
            ];
            return self
                .complete(
                    node,
                    &path,
                    &params,
                    Outcome::Ok {
                        output,
                        ports,
                        note: Some(format!("en seco: habría ejecutado `{}`", spec.type_id)),
                    },
                    StepState::Simulated,
                    ctx,
                    (started_at, started, 0, false, 1),
                )
                .await;
        }

        if spec.category == Category::Human {
            return self.human(node, spec, &params, &path, ctx).await;
        }

        // 4. Control de flujo.
        if spec.is_control() {
            let execute = self.control(node_pos, spec, &params, &path, ctx);
            let result = match node.timeout.as_deref().and_then(util::parse_duration) {
                Some(limit) => match timeout(limit, execute).await {
                    Ok(result) => result,
                    Err(_)
                        if spec.body_ports().is_empty() && spec.type_id != "flow.sub_workflow" =>
                    {
                        Ok(Outcome::Err(format!("«{}» superó su plazo", node.id)))
                    }
                    Err(_) => Err(Abort::Infrastructure(format!(
                        "«{}» superó su plazo durante la ejecución de sus pasos",
                        node.id
                    ))),
                },
                None => execute.await,
            };
            if let Err(Abort::Stop {
                message, output, ..
            }) = &result
            {
                self.record(Rec {
                    path: &path,
                    node_id: &node.id,
                    node_type: &node.kind,
                    attempt: 1,
                    state: StepState::Completed,
                    input: params.clone(),
                    output: output.clone(),
                    error: None,
                    ports: Vec::new(),
                    started_at,
                    started,
                    tokens: 0,
                    untrusted: false,
                    note: message.clone(),
                })
                .await?;
            }
            return self
                .complete(
                    node,
                    &path,
                    &params,
                    result?,
                    StepState::Completed,
                    ctx,
                    (started_at, started, 0, false, 1),
                )
                .await;
        }

        // 5. Nodo simple con reintentos y plazo.
        let attempts = node.retry.as_ref().map_or(1, |retry| retry.max.max(1));
        let node_timeout = node
            .timeout
            .as_deref()
            .and_then(util::parse_duration)
            .map_or(self.inner.limits.node_timeout, |own| {
                own.min(self.inner.limits.node_timeout)
            });
        let env = Env {
            inner: self.inner,
            shared: self.shared,
            def: self.def,
        };
        let mut last_error = String::new();
        for attempt in 1..=attempts {
            self.check_live()?;
            if attempt > 1 {
                self.check_step_limit()?;
            }
            let attempt_started = Instant::now();
            let attempt_at = now_secs();
            let key = format!("{}:{path}:{attempt}", self.shared.run_id);
            if reusable && !self.shared.dry {
                self.record(Rec {
                    path: &path,
                    node_id: &node.id,
                    node_type: &node.kind,
                    attempt,
                    state: StepState::Running,
                    input: params.clone(),
                    output: Value::Null,
                    error: None,
                    ports: Vec::new(),
                    started_at: attempt_at,
                    started: attempt_started,
                    tokens: 0,
                    untrusted: false,
                    note: None,
                })
                .await?;
            }
            let execute = async {
                if spec.type_id == "llm.call" {
                    // Waiting for a slot still counts against the run's deadline,
                    // but the node's own timeout starts only after admission.
                    let Ok(permit) = Arc::clone(&self.inner.llm_slots).acquire_owned().await else {
                        return Ok(Err("no se pudo obtener un cupo del modelo".into()));
                    };
                    timeout(node_timeout, nodes::llm_node(&env, &params, &key, permit)).await
                } else {
                    timeout(
                        node_timeout,
                        nodes::run(&env, &spec.type_id, &params, ctx, &key),
                    )
                    .await
                }
            };
            let result = tokio::select! {
                biased;
                () = self.shared.cancel.cancelled() => return Err(Abort::Cancelled),
                () = self.shared.clock.wait() => return Err(Abort::TimedOut),
                r = execute => r,
            };
            let outcome: Result<Done, String> = match result {
                Ok(done) => done,
                Err(_) if reusable && !self.shared.dry => {
                    return Err(Abort::Infrastructure(format!(
                        "se agotó el plazo de «{path}» sin poder confirmar su efecto"
                    )));
                }
                Err(_) => Err(format!(
                    "superó el plazo de {} s",
                    node_timeout.as_secs().max(1)
                )),
            };
            match outcome {
                Ok(done) => {
                    let ports = ports_of(&[spec
                        .output_ports(&params)
                        .first()
                        .map_or("out", String::as_str)]);
                    return self
                        .complete(
                            node,
                            &path,
                            &params,
                            Outcome::Ok {
                                output: done.output,
                                ports,
                                note: done.note,
                            },
                            if self.shared.dry && reusable {
                                StepState::Simulated
                            } else {
                                StepState::Completed
                            },
                            ctx,
                            (
                                attempt_at,
                                attempt_started,
                                done.tokens,
                                done.untrusted,
                                attempt,
                            ),
                        )
                        .await;
                }
                Err(message) => {
                    self.record(Rec::failed(
                        &path,
                        node,
                        attempt,
                        params.clone(),
                        &message,
                        attempt_at,
                        attempt_started,
                    ))
                    .await?;
                    last_error = message;
                    if attempt < attempts {
                        let delay = backoff(node.retry.as_ref(), attempt);
                        tokio::select! {
                            biased;
                            () = self.shared.cancel.cancelled() => return Err(Abort::Cancelled),
                            () = self.shared.clock.wait() => return Err(Abort::TimedOut),
                            () = sleep(delay) => {}
                        }
                    }
                }
            }
        }
        self.apply_error_policy(node, &last_error, ctx)
    }

    /// Detiene la rama hasta que la persona responda o venza el plazo del
    /// nodo (`timeout`, 24 h por defecto y 7 días como mucho).
    async fn human(
        &self,
        node: &crate::model::Node,
        spec: &ComponentSpec,
        params: &Value,
        path: &str,
        ctx: &mut Ctx,
    ) -> Result<Flow, Abort> {
        let started = Instant::now();
        let limit = node
            .timeout
            .as_deref()
            .and_then(util::parse_duration)
            .unwrap_or(human::DEFAULT_WAIT)
            .min(human::MAX_WAIT);
        let previous = self.shared.waiting_since.get(path).copied();
        let since = previous.unwrap_or_else(now_secs);
        let remaining = Duration::from_secs(
            since
                .saturating_add(limit.as_secs())
                .saturating_sub(now_secs()),
        );
        let (sender, receiver) = oneshot::channel();
        let key = (self.shared.run_id.clone(), path.to_owned());
        // Se registra antes de publicar el paso: quien lo ve ya puede responder.
        let _open = OpenPause {
            inner: self.inner,
            key: key.clone(),
        };
        if let Ok(mut pending) = self.inner.pending.lock() {
            pending.insert(
                key,
                human::Pending {
                    node_type: spec.type_id.clone(),
                    params: params.clone(),
                    sender,
                },
            );
        }
        self.record(Rec {
            path,
            node_id: &node.id,
            node_type: &node.kind,
            attempt: 1,
            state: StepState::Waiting,
            input: params.clone(),
            output: Value::Null,
            error: None,
            ports: Vec::new(),
            started_at: since,
            started,
            tokens: 0,
            untrusted: false,
            note: None,
        })
        .await?;
        self.park().await?;
        if previous.is_none() {
            let title = params["title"].as_str().unwrap_or("Te espero");
            let message = params["message"]
                .as_str()
                .unwrap_or("Un workflow necesita tu respuesta.");
            let notice = format!("{}:{path}:aviso", self.shared.run_id);
            // El aviso es una cortesía: sin él la pausa sigue en la ventana.
            let _ = self.inner.host.notify(&notice, title, message).await;
        }
        let answered = tokio::select! {
            biased;
            () = self.shared.cancel.cancelled() => Err(Abort::Cancelled),
            answered = receiver => Ok(answered.ok()),
            () = sleep(remaining) => Ok(None),
        };
        self.unpark().await?;
        let (output, port, note) = match answered? {
            Some(answered) => (answered.output, answered.port, None),
            None => (
                json!({"expired": true}),
                human::EXPIRED,
                Some("venció sin respuesta".to_owned()),
            ),
        };
        self.complete(
            node,
            path,
            params,
            Outcome::Ok {
                output,
                ports: ports_of(&[port]),
                note,
            },
            StepState::Completed,
            ctx,
            (since, started, 0, false, 1),
        )
        .await
    }

    /// Detiene el reloj y, con la primera pausa, deja el run en espera.
    async fn park(&self) -> Result<(), Abort> {
        let _state = self.shared.state_lock.lock().await;
        if self.shared.clock.pause() {
            if let Some(parked) = &self.shared.parked {
                parked.set(true);
            }
            self.set_run_state(RunState::WaitingForHuman).await?;
        }
        Ok(())
    }

    /// Reanuda el reloj y, sin más pausas, devuelve el run a `running`.
    async fn unpark(&self) -> Result<(), Abort> {
        let _state = self.shared.state_lock.lock().await;
        if self.shared.clock.resume() {
            if let Some(parked) = &self.shared.parked {
                parked.set(false);
            }
            self.set_run_state(RunState::Running).await?;
        }
        Ok(())
    }

    async fn set_run_state(&self, state: RunState) -> Result<(), Abort> {
        let failed =
            |error: crate::repository::StoreError| Abort::Infrastructure(error.to_string());
        if let Some(mut run) = self
            .inner
            .runs
            .get_run(&self.shared.run_id)
            .await
            .map_err(failed)?
        {
            run.state = state;
            self.inner.runs.update_run(&run).await.map_err(failed)?;
            self.inner.emit(&run.workflow_id, &run.id);
        }
        Ok(())
    }

    /// Evita ejecutar otro efecto cuando el historial ya llegó al tope.
    fn check_step_limit(&self) -> Result<(), Abort> {
        if self
            .shared
            .step_budget
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |remaining| {
                remaining.checked_sub(1)
            })
            .is_err()
        {
            return Err(Abort::Infrastructure(format!(
                "superó el máximo de {} pasos por run",
                self.inner.limits.max_steps
            )));
        }
        Ok(())
    }

    /// Deja constancia de un nodo terminado y arma qué aristas se toman.
    #[allow(clippy::too_many_arguments)]
    async fn complete(
        &self,
        node: &crate::model::Node,
        path: &str,
        params: &Value,
        outcome: Outcome,
        state: StepState,
        ctx: &mut Ctx,
        (started_at, started, tokens, untrusted, attempt): (u64, Instant, u64, bool, u32),
    ) -> Result<Flow, Abort> {
        match outcome {
            Outcome::Ok {
                output,
                ports,
                note,
            } => {
                self.record(Rec {
                    path,
                    node_id: &node.id,
                    node_type: &node.kind,
                    attempt,
                    state,
                    input: params.clone(),
                    output: output.clone(),
                    error: None,
                    ports: ports.clone(),
                    started_at,
                    started,
                    tokens,
                    untrusted,
                    note,
                })
                .await?;
                ctx.nodes
                    .insert(node.id.clone(), json!({"output": output.clone()}));
                ctx.last = output;
                Ok(Flow {
                    ran: true,
                    ok: true,
                    ports: Some(ports),
                })
            }
            Outcome::Err(message) => {
                self.record(Rec::failed(
                    path,
                    node,
                    attempt,
                    params.clone(),
                    &message,
                    started_at,
                    started,
                ))
                .await?;
                self.apply_error_policy(node, &message, ctx)
            }
        }
    }

    fn apply_error_policy(
        &self,
        node: &crate::model::Node,
        message: &str,
        ctx: &mut Ctx,
    ) -> Result<Flow, Abort> {
        match node.on_error {
            OnError::Fail => Err(Abort::Failed(format!("«{}»: {message}", node.id))),
            OnError::Continue | OnError::Route => {
                ctx.nodes
                    .insert(node.id.clone(), json!({"output": null, "error": message}));
                ctx.last = Value::Null;
                Ok(Flow {
                    ran: true,
                    ok: node.on_error == OnError::Continue,
                    ports: None,
                })
            }
        }
    }

    /// `flow.throttle`: el último paso queda en el estado del workflow junto con
    /// el run que pasó, para que ese run no se bloquee a sí mismo si se reanuda.
    async fn throttle(&self, node_id: &str, params: &Value) -> Result<Outcome, Abort> {
        let raw = params.get("every").and_then(Value::as_str).unwrap_or("");
        let Some(every) = util::parse_duration(raw) else {
            return Ok(Outcome::Err(format!("`{raw}` no es una duración")));
        };
        let suffix = params.get("key").and_then(Value::as_str).unwrap_or("");
        let key = format!("throttle:{node_id}:{suffix}");
        let _gate = self.inner.state_gate.lock().await;
        let state = match self.inner.runs.state_all(&self.shared.workflow_id).await {
            Ok(state) => state,
            Err(error) => return Ok(Outcome::Err(format!("no se pudo leer el estado: {error}"))),
        };
        let now = super::now_secs();
        let open = state.get(&key).is_none_or(|last| {
            last["run"] == self.shared.run_id.as_str()
                || now.saturating_sub(last["at"].as_u64().unwrap_or(0)) >= every.as_secs()
        });
        if open && !self.shared.dry {
            let value = json!({"at": now, "run": self.shared.run_id});
            if let Err(error) = self
                .inner
                .runs
                .state_set(&self.shared.workflow_id, &key, &value, now)
                .await
            {
                return Ok(Outcome::Err(format!(
                    "no se pudo guardar el estado: {error}"
                )));
            }
        }
        Ok(Outcome::Ok {
            output: Value::Bool(open),
            ports: ports_of(&[if open { "pass" } else { "blocked" }]),
            note: self
                .shared
                .dry
                .then(|| "en seco: el paso no se registró".into()),
        })
    }

    /// `flow.wait_for_event`: espera en memoria al próximo evento que coincida.
    async fn wait_for_event(&self, params: &Value) -> Result<Outcome, Abort> {
        // La suscripción va primero: nada de lo que ocurra desde acá se pierde.
        let mut events = self.inner.app_events.subscribe();
        let wanted = params.get("event").and_then(Value::as_str).unwrap_or("");
        let source = params.get("workflow").and_then(Value::as_str);
        let raw = params.get("timeout").and_then(Value::as_str).unwrap_or("");
        let Some(timeout) = util::parse_duration(raw) else {
            return Ok(Outcome::Err(format!("`{raw}` no es una duración")));
        };
        let received = |output: Value, note: Option<String>| Outcome::Ok {
            output,
            ports: ports_of(&["received"]),
            note,
        };
        if self.shared.dry {
            return Ok(received(
                json!({"event": wanted, "source": source, "detail": ""}),
                Some("en seco: no se esperó el evento".into()),
            ));
        }
        let matching = async {
            loop {
                match events.recv().await {
                    Ok(event) if event.event == wanted && event.source.as_deref() == source => {
                        return Some(event);
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        };
        let found = tokio::select! {
            biased;
            () = self.shared.cancel.cancelled() => return Err(Abort::Cancelled),
            () = self.shared.clock.wait() => return Err(Abort::TimedOut),
            found = matching => found,
            () = sleep(timeout) => None,
        };
        Ok(match found {
            Some(event) => received(
                json!({"event": event.event, "source": event.source, "detail": event.detail}),
                None,
            ),
            None => Outcome::Ok {
                output: json!({"event": null, "source": null, "detail": ""}),
                ports: ports_of(&["timeout"]),
                note: None,
            },
        })
    }

    /// Nodos de control de flujo.
    async fn control(
        &self,
        node_pos: usize,
        spec: &ComponentSpec,
        params: &Value,
        path: &str,
        ctx: &mut Ctx,
    ) -> Result<Outcome, Abort> {
        let node = &self.def.nodes[node_pos];
        let done = |output: Value| Outcome::Ok {
            output,
            ports: ports_of(&["out"]),
            note: None,
        };
        match spec.type_id.as_str() {
            "flow.if" => {
                let verdict = util::truthy(params.get("cond").unwrap_or(&Value::Null));
                Ok(Outcome::Ok {
                    output: Value::Bool(verdict),
                    ports: ports_of(&[if verdict { "true" } else { "false" }]),
                    note: None,
                })
            }
            "flow.switch" => {
                let value = params.get("value").unwrap_or(&Value::Null);
                let chosen = params
                    .get("cases")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find(|case| util::same(case.get("equals").unwrap_or(&Value::Null), value))
                    .and_then(|case| case.get("name").and_then(Value::as_str))
                    .unwrap_or("default")
                    .to_owned();
                Ok(Outcome::Ok {
                    output: value.clone(),
                    ports: vec![chosen],
                    note: None,
                })
            }
            "flow.parallel" | "flow.join" => Ok(done(Value::Null)),
            "flow.throttle" => self.throttle(&node.id, params).await,
            "flow.wait_for_event" => self.wait_for_event(params).await,
            "flow.wait" | "flow.debounce" => {
                // El debounce es una espera que el modo `restart` cancela.
                let raw = params
                    .get("duration")
                    .or_else(|| params.get("quiet"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let Some(duration) = util::parse_duration(raw) else {
                    return Ok(Outcome::Err(format!("`{raw}` no es una duración")));
                };
                if !self.shared.dry {
                    tokio::select! {
                        biased;
                        () = self.shared.cancel.cancelled() => return Err(Abort::Cancelled),
                        () = self.shared.clock.wait() => return Err(Abort::TimedOut),
                        () = sleep(duration) => {}
                    }
                }
                Ok(done(Value::Null))
            }
            "flow.stop" => Err(Abort::Stop {
                ok: params.get("status").and_then(Value::as_str) != Some("error"),
                message: params
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                output: params.get("output").cloned().unwrap_or(Value::Null),
            }),
            "flow.sub_workflow" => self.sub_workflow(&node.id, params, path, ctx).await,
            "flow.for_each" => self.for_each(node_pos, params, path, ctx).await,
            "flow.while" => self.while_loop(node_pos, params, path, ctx).await,
            "flow.try" => self.try_catch(node_pos, path, ctx).await,
            other => Ok(Outcome::Err(format!(
                "«{}»: el motor no conoce `{other}`",
                node.id
            ))),
        }
    }

    async fn for_each(
        &self,
        node_pos: usize,
        params: &Value,
        path: &str,
        ctx: &mut Ctx,
    ) -> Result<Outcome, Abort> {
        let Some(items) = params.get("items").and_then(Value::as_array) else {
            return Ok(Outcome::Err("`items` no dio una lista".into()));
        };
        let max = params
            .get("max_items")
            .and_then(Value::as_u64)
            .unwrap_or(1000);
        if items.len() as u64 > max {
            return Ok(Outcome::Err(format!(
                "la lista tiene {} elementos y el tope es {max}",
                items.len()
            )));
        }
        let scope = self.scope_of(node_pos, &["each"]);
        let entries = self.entries_of(node_pos, Some(&["each"]));
        let saved = ctx.loop_ctx.clone();
        let mut results = Vec::with_capacity(items.len());
        let concurrency = params["concurrency"].as_u64().unwrap_or(1).clamp(1, 10) as usize;
        if concurrency > 1 {
            let baseline = ctx.clone();
            let scope = &scope;
            let entries = &entries;
            let contexts: Vec<_> = items
                .iter()
                .enumerate()
                .map(|(position, item)| loop_item(position, item, items.len()))
                .collect();
            let executions = contexts
                .into_iter()
                .enumerate()
                .map(|(position, loop_ctx)| {
                    let mut branch = baseline.clone();
                    async move {
                        branch.loop_ctx = loop_ctx;
                        branch.last = Value::Null;
                        self.walk(scope, entries, &format!("{path}[{position}]/"), &mut branch)
                            .await?;
                        Ok::<_, Abort>(branch)
                    }
                });
            let mut branches = stream::iter(executions).buffered(concurrency);
            while let Some(branch) = branches.next().await {
                match branch {
                    Ok(branch) => {
                        results.push(branch.last);
                        if self.shared.dry {
                            ctx.state.extend(
                                branch
                                    .state
                                    .into_iter()
                                    .filter(|(key, value)| baseline.state.get(key) != Some(value)),
                            );
                        }
                    }
                    Err(Abort::Failed(message)) => return Ok(Outcome::Err(message)),
                    Err(other) => return Err(other),
                }
            }
            if !self.shared.dry {
                ctx.state = self
                    .inner
                    .runs
                    .state_all(&self.def.id)
                    .await
                    .map_err(|error| Abort::Infrastructure(error.to_string()))?;
            }
            return Ok(Outcome::Ok {
                output: json!({"results": results}),
                ports: ports_of(&["done"]),
                note: None,
            });
        }
        for (position, item) in items.iter().enumerate() {
            ctx.loop_ctx = loop_item(position, item, items.len());
            ctx.last = Value::Null;
            let prefix = format!("{path}[{position}]/");
            match self.walk(&scope, &entries, &prefix, ctx).await {
                Ok(_) => results.push(ctx.last.clone()),
                Err(Abort::Failed(message)) => {
                    ctx.loop_ctx = saved;
                    return Ok(Outcome::Err(message));
                }
                Err(other) => return Err(other),
            }
        }
        ctx.loop_ctx = saved;
        Ok(Outcome::Ok {
            output: json!({"results": results}),
            ports: ports_of(&["done"]),
            note: None,
        })
    }

    async fn while_loop(
        &self,
        node_pos: usize,
        params: &Value,
        path: &str,
        ctx: &mut Ctx,
    ) -> Result<Outcome, Abort> {
        let node = &self.def.nodes[node_pos];
        let Some(condition) = node.params.get("cond").and_then(Value::as_str) else {
            return Ok(Outcome::Err("falta `cond`".into()));
        };
        let max = params
            .get("max_iterations")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let scope = self.scope_of(node_pos, &["body"]);
        let entries = self.entries_of(node_pos, Some(&["body"]));
        let saved = ctx.loop_ctx.clone();
        let mut iteration: u64 = 0;
        loop {
            self.check_live()?;
            ctx.loop_ctx = json!({"index": iteration});
            let verdict = match self.inner.expr.eval(condition, &ctx.scope()) {
                Ok(value) => util::truthy(&value),
                Err(error) => {
                    ctx.loop_ctx = saved;
                    return Ok(Outcome::Err(format!("`cond`: {error}")));
                }
            };
            if !verdict {
                break;
            }
            if iteration >= max {
                ctx.loop_ctx = saved;
                return Ok(Outcome::Err(format!(
                    "la condición seguía verdadera tras {max} iteraciones"
                )));
            }
            ctx.last = Value::Null;
            let prefix = format!("{path}[{iteration}]/");
            match self.walk(&scope, &entries, &prefix, ctx).await {
                Ok(_) => {}
                Err(Abort::Failed(message)) => {
                    ctx.loop_ctx = saved;
                    return Ok(Outcome::Err(message));
                }
                Err(other) => return Err(other),
            }
            iteration += 1;
        }
        ctx.loop_ctx = saved;
        Ok(Outcome::Ok {
            output: json!({"iterations": iteration}),
            ports: ports_of(&["done"]),
            note: None,
        })
    }

    async fn try_catch(
        &self,
        node_pos: usize,
        path: &str,
        ctx: &mut Ctx,
    ) -> Result<Outcome, Abort> {
        let node = &self.def.nodes[node_pos];
        let try_scope = self.scope_of(node_pos, &["try"]);
        let try_entries = self.entries_of(node_pos, Some(&["try"]));
        let error = match self
            .walk(&try_scope, &try_entries, &format!("{path}.try/"), ctx)
            .await
        {
            Ok(_) => Value::Null,
            Err(Abort::Failed(message)) => {
                ctx.nodes
                    .insert(node.id.clone(), json!({"output": {"error": message}}));
                let scope = self.scope_of(node_pos, &["catch"]);
                let entries = self.entries_of(node_pos, Some(&["catch"]));
                match self
                    .walk(&scope, &entries, &format!("{path}.catch/"), ctx)
                    .await
                {
                    Ok(_) => {}
                    Err(Abort::Failed(inner)) => return Ok(Outcome::Err(inner)),
                    Err(other) => return Err(other),
                }
                Value::String(message)
            }
            Err(other) => return Err(other),
        };
        Ok(Outcome::Ok {
            output: json!({"error": error}),
            ports: ports_of(&["done"]),
            note: None,
        })
    }

    async fn sub_workflow(
        &self,
        node_id: &str,
        params: &Value,
        path: &str,
        ctx: &Ctx,
    ) -> Result<Outcome, Abort> {
        if self.ancestors.len() > MAX_DEPTH as usize {
            return Ok(Outcome::Err(format!(
                "se alcanzó la profundidad máxima de {MAX_DEPTH} sub-workflows"
            )));
        }
        let Some(id) = params.get("workflow").and_then(Value::as_str) else {
            return Ok(Outcome::Err("falta `workflow`".into()));
        };
        if self.ancestors.iter().any(|ancestor| ancestor == id) {
            return Ok(Outcome::Err(format!(
                "llamada recursiva al workflow `{id}`"
            )));
        }
        // El reintento solo fija la versión del workflow raíz. Si ya hubo
        // efectos en el hijo, no se pueden reutilizar contra una versión que
        // pudo cambiar desde el run original.
        let prefix = format!("{path}/");
        if self
            .shared
            .reuse
            .keys()
            .any(|step| step.starts_with(&prefix))
        {
            return Err(Abort::Infrastructure(format!(
                "no se puede reintentar «{path}»: el sub-workflow ya registró pasos"
            )));
        }
        let record = match self.inner.workflows.get(id).await {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(Outcome::Err(format!("el workflow `{id}` no existe"))),
            Err(error) => return Ok(Outcome::Err(error.to_string())),
        };
        if !self.shared.dry
            && !matches!(
                record.summary.status,
                WorkflowStatus::Approved | WorkflowStatus::Active
            )
        {
            return Ok(Outcome::Err(format!(
                "el workflow `{id}` está en borrador o en pausa"
            )));
        }
        let definition = record.definition;
        if let Some(issue) = validate(&definition, &self.inner.catalog)
            .into_iter()
            .next()
        {
            return Ok(Outcome::Err(format!(
                "el workflow `{id}` no es válido: {}",
                issue.message
            )));
        }
        // Lo que este run ya recibió como no confiable, más lo que él mismo pasa:
        // el hijo no puede llevarlo a una ruta ni a una URL.
        let received: BTreeSet<String> = ctx
            .trigger
            .get("untrusted")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let untrusted =
            crate::taint::tainted_call_inputs(self.def, &self.inner.catalog, node_id, &received);
        if let Some(issue) =
            crate::taint::taint_issues(&definition, &self.inner.catalog, &untrusted)
                .into_iter()
                .next()
        {
            return Ok(Outcome::Err(format!(
                "el workflow `{id}` recibiría datos no confiables: {}",
                issue.message
            )));
        }
        let inputs = params.get("inputs").cloned().unwrap_or_else(|| json!({}));
        if let Err(error) = super::check_inputs(&definition, &inputs) {
            return Ok(Outcome::Err(error.to_string()));
        }
        let result = Box::pin(run_body(
            self.inner,
            self.shared,
            Arc::new(definition),
            inputs,
            json!({"kind": "sub_workflow", "parent": self.def.id, "untrusted": untrusted}),
            self.ancestors.clone(),
            prefix,
            None,
        ))
        .await;
        match result {
            Ok(output) => Ok(Outcome::Ok {
                output,
                ports: ports_of(&["out"]),
                note: None,
            }),
            Err(Abort::Failed(message)) => Ok(Outcome::Err(message)),
            Err(other) => Err(other),
        }
    }
}

/// Datos de una iteración, indexada desde cero, que ven sus expresiones.
fn loop_item(position: usize, item: &Value, length: usize) -> Value {
    json!({"item": item, "index": position, "first": position == 0,
        "last": position + 1 == length, "length": length})
}

/// Un registro de paso por armar.
struct Rec<'a> {
    path: &'a str,
    node_id: &'a str,
    node_type: &'a str,
    attempt: u32,
    state: StepState,
    input: Value,
    output: Value,
    error: Option<String>,
    ports: Vec<String>,
    started_at: u64,
    started: Instant,
    tokens: u64,
    untrusted: bool,
    note: Option<String>,
}

impl<'a> Rec<'a> {
    fn failed(
        path: &'a str,
        node: &'a crate::model::Node,
        attempt: u32,
        input: Value,
        message: &str,
        started_at: u64,
        started: Instant,
    ) -> Self {
        Self {
            path,
            node_id: &node.id,
            node_type: &node.kind,
            attempt,
            state: StepState::Failed,
            input,
            output: Value::Null,
            error: Some(message.to_owned()),
            ports: Vec::new(),
            started_at,
            started,
            tokens: 0,
            untrusted: false,
            note: None,
        }
    }
}

/// Espera entre intentos: fija o doble en cada intento, con tope de 1 minuto.
fn backoff(retry: Option<&crate::model::Retry>, attempt: u32) -> Duration {
    let initial = retry
        .and_then(|retry| retry.initial.as_deref())
        .and_then(util::parse_duration)
        .unwrap_or(Duration::from_secs(1));
    let scaled = match retry.map(|retry| retry.backoff) {
        Some(Backoff::Fixed) => initial,
        _ => initial.saturating_mul(2u32.saturating_pow(attempt.saturating_sub(1))),
    };
    scaled.min(Duration::from_secs(60))
}

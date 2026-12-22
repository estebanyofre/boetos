/**
 * Operaciones puras del editor de workflows (TK #58): no tocan la UI ni el host,
 * así se prueban con `node --test`. Todas devuelven una definición nueva; nunca
 * mutan la que reciben.
 */
import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
import type { Edge } from '../shared/workflow-ipc/Edge';
import type { EdgeWhen } from '../shared/workflow-ipc/EdgeWhen';
import type { Node } from '../shared/workflow-ipc/Node';
import type { Workflow } from '../shared/workflow-ipc/Workflow';

type Json = unknown;
type Ui = { positions?: Record<string, { x: number; y: number }>; notes?: Note[] };

/** Nota adhesiva del lienzo: vive en `ui`, fuera del hash de contenido. */
export interface Note { id: string; text: string; x: number; y: number }

const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

/** `tipo@versión` → `tipo`. */
const base = (kind: string) => (kind.includes('@') ? kind.slice(0, kind.indexOf('@')) : kind);

function ui(def: Workflow): Ui {
  return (def.ui && typeof def.ui === 'object' ? def.ui : {}) as Ui;
}

/** Posiciones guardadas, o un objeto vacío. */
export function positions(def: Workflow): Record<string, { x: number; y: number }> {
  return ui(def).positions ?? {};
}

/** Notas adhesivas guardadas. */
export function notes(def: Workflow): Note[] {
  return ui(def).notes ?? [];
}

/** Copia de `def` con `ui` cambiado por `change`. */
export function withUi(def: Workflow, change: (current: Ui) => Ui): Workflow {
  return { ...def, ui: change(clone(ui(def))) as Json } as Workflow;
}

/** Fija la posición de un nodo o disparador (`t:<id>` para disparadores). */
export function setPosition(def: Workflow, id: string, x: number, y: number): Workflow {
  return withUi(def, (current) => ({ ...current, positions: { ...current.positions, [id]: { x, y } } }));
}

/** Primer id libre `<base>`, `<base>_2`, `<base>_3`… entre nodos, disparadores y notas. */
export function freeId(def: Workflow, wanted: string): string {
  const stem = wanted.replace(/[^A-Za-z0-9_]/g, '_').replace(/^[^A-Za-z_]+/, '') || 'nodo';
  const taken = new Set([...def.nodes.map((n) => n.id), ...def.triggers.map((t) => t.id), ...notes(def).map((n) => n.id)]);
  if (!taken.has(stem)) return stem;
  for (let i = 2; ; i++) if (!taken.has(`${stem}_${i}`)) return `${stem}_${i}`;
}

/** Id base sugerido para un componente: `notify.toast` → `toast`. */
export function suggestedId(type: string): string {
  return type.split('.').pop() ?? 'nodo';
}

/** Parámetros iniciales: el primer ejemplo de la ficha, o un objeto vacío. */
export function initialParams(spec: ComponentSpec | undefined): Json {
  const example = spec?.examples?.[0];
  return example !== undefined ? clone(example) : {};
}

/** Agrega un nodo (o disparador si la ficha es de esa categoría) con parámetros de ejemplo. */
export function addComponent(def: Workflow, spec: ComponentSpec, at?: { x: number; y: number }): { def: Workflow; id: string } {
  const id = freeId(def, suggestedId(spec.type));
  let next: Workflow;
  if (spec.category === 'trigger') {
    next = { ...clone(def), triggers: [...def.triggers, { id, type: spec.type, params: initialParams(spec) as never }] };
  } else {
    const node: Node = { id, type: spec.type, params: initialParams(spec) as never, timeout: null, retry: null, on_error: 'fail', note: null };
    next = { ...clone(def), nodes: [...def.nodes, node] };
  }
  if (at) next = setPosition(next, spec.category === 'trigger' ? `t:${id}` : id, at.x, at.y);
  return { def: next, id };
}

/** Quita nodos y disparadores (por id de lienzo) con sus aristas y posiciones. */
export function removeItems(def: Workflow, ids: string[]): Workflow {
  const gone = new Set(ids);
  const nodeIds = new Set(def.nodes.filter((n) => gone.has(n.id)).map((n) => n.id));
  const triggerIds = new Set(def.triggers.filter((t) => gone.has(`t:${t.id}`) || gone.has(t.id)).map((t) => t.id));
  const next: Workflow = {
    ...clone(def),
    nodes: def.nodes.filter((n) => !nodeIds.has(n.id)),
    triggers: def.triggers.filter((t) => !triggerIds.has(t.id)),
    edges: def.edges.filter((e) => !nodeIds.has(e.from) && !nodeIds.has(e.to)),
  };
  return withUi(next, (current) => {
    const kept = { ...current.positions };
    for (const id of nodeIds) delete kept[id];
    for (const id of triggerIds) delete kept[`t:${id}`];
    return { ...current, positions: kept, notes: (current.notes ?? []).filter((n) => !gone.has(n.id)) };
  });
}

/** ¿`to` es alcanzable desde `from` siguiendo aristas? (para no cerrar ciclos). */
export function reaches(def: Workflow, from: string, to: string): boolean {
  const seen = new Set<string>();
  const stack = [from];
  while (stack.length) {
    const at = stack.pop()!;
    if (at === to) return true;
    if (seen.has(at)) continue;
    seen.add(at);
    for (const edge of def.edges) if (edge.from === at) stack.push(edge.to);
  }
  return false;
}

/** Puertos de salida válidos de un nodo según su ficha; sin ficha, cualquiera. */
export function outputPorts(def: Workflow, id: string, catalog: Map<string, ComponentSpec>): string[] {
  const node = def.nodes.find((n) => n.id === id);
  const spec = node ? catalog.get(base(node.type)) : undefined;
  // Los puertos de `flow.switch` salen de sus casos, no de la ficha (como `output_ports` en Rust).
  if (node && spec?.type === 'flow.switch') {
    const cases = (node.params as { cases?: { name?: unknown }[] } | null)?.cases;
    const names = (Array.isArray(cases) ? cases : []).map((item) => item?.name).filter((name): name is string => typeof name === 'string');
    return [...new Set([...names, 'default'])];
  }
  return spec?.ports?.length ? spec.ports : ['out'];
}

/**
 * Motivo por el que una conexión no vale, o `null` si vale. Las razones son claves
 * de i18n (`wf.conn.*`). Los disparadores se nombran `t:<id>` en el lienzo.
 */
export function connectionProblem(
  def: Workflow,
  from: string,
  port: string | null,
  to: string,
  catalog: Map<string, ComponentSpec>,
): string | null {
  const source = from.startsWith('t:') ? from.slice(2) : from;
  const fromTrigger = from.startsWith('t:');
  if (to.startsWith('t:')) return 'wf.conn.toTrigger';
  if (!def.nodes.some((n) => n.id === to)) return 'wf.conn.unknown';
  if (!fromTrigger && !def.nodes.some((n) => n.id === source)) return 'wf.conn.unknown';
  if (source === to) return 'wf.conn.self';
  if (!fromTrigger) {
    const ports = outputPorts(def, source, catalog);
    if (port && !ports.includes(port)) return 'wf.conn.port';
    if (reaches(def, to, source)) return 'wf.conn.cycle';
    if (def.edges.some((e) => e.from === source && e.to === to && (e.port ?? 'out') === (port ?? 'out'))) return 'wf.conn.duplicate';
  }
  return null;
}

/** Agrega una arista entre nodos; las de disparadores no existen en el modelo (apuntan a las raíces). */
export function connect(def: Workflow, from: string, port: string | null, to: string, when: EdgeWhen = 'success'): Workflow {
  if (from.startsWith('t:')) return def;
  const edge: Edge = { from, to, port: port && port !== 'out' ? port : null, when };
  return { ...clone(def), edges: [...def.edges, edge] };
}

/** Quita una arista exacta. */
export function disconnect(def: Workflow, from: string, port: string | null, to: string): Workflow {
  const wanted = port && port !== 'out' ? port : null;
  return { ...clone(def), edges: def.edges.filter((e) => !(e.from === from && e.to === to && (e.port ?? null) === wanted)) };
}

/** Cambia cuándo sigue una arista (`success`, `error`, `always`). */
export function setEdgeWhen(def: Workflow, index: number, when: EdgeWhen): Workflow {
  const next = clone(def);
  if (next.edges[index]) next.edges[index].when = when;
  return next;
}

/** Fija un valor en `params` siguiendo una ruta con puntos (`detect.strategy`); `undefined` borra la clave. */
export function setPath(value: Json, path: string[], next: Json): Json {
  const root = (value && typeof value === 'object' && !Array.isArray(value) ? clone(value) : {}) as Record<string, Json>;
  let cursor = root;
  for (const key of path.slice(0, -1)) {
    const child = cursor[key];
    cursor[key] = child && typeof child === 'object' && !Array.isArray(child) ? child : {};
    cursor = cursor[key] as Record<string, Json>;
  }
  const last = path[path.length - 1];
  if (next === undefined) delete cursor[last];
  else cursor[last] = next;
  return root;
}

/** Cambia un campo de un nodo (`params`, `timeout`, `retry`, `on_error`, `note`). */
export function patchNode(def: Workflow, id: string, patch: Partial<Node>): Workflow {
  return { ...clone(def), nodes: def.nodes.map((n) => (n.id === id ? { ...n, ...clone(patch) } : n)) };
}

/** Cambia los parámetros de un disparador. */
export function patchTrigger(def: Workflow, id: string, patch: { type?: string; params?: Json }): Workflow {
  return { ...clone(def), triggers: def.triggers.map((t) => (t.id === id ? ({ ...t, ...clone(patch) } as typeof t) : t)) };
}

/** Lo que `copyItems` deja en el portapapeles: nodos y las aristas entre ellos. */
export interface Clip { nodes: Node[]; edges: Edge[]; positions: Record<string, { x: number; y: number }> }

export function copyItems(def: Workflow, ids: string[]): Clip {
  const chosen = new Set(ids);
  const nodes = def.nodes.filter((n) => chosen.has(n.id));
  const kept = new Set(nodes.map((n) => n.id));
  const pos = positions(def);
  return {
    nodes: clone(nodes),
    edges: clone(def.edges.filter((e) => kept.has(e.from) && kept.has(e.to))),
    positions: Object.fromEntries(nodes.filter((n) => pos[n.id]).map((n) => [n.id, pos[n.id]])),
  };
}

/** Pega con ids nuevos, desplazados `offset` px; devuelve la definición y los ids creados. */
export function pasteItems(def: Workflow, clip: Clip, offset = 40): { def: Workflow; ids: string[] } {
  let next = clone(def);
  const map = new Map<string, string>();
  for (const node of clip.nodes) {
    const id = freeId(next, node.id);
    map.set(node.id, id);
    next = { ...next, nodes: [...next.nodes, { ...clone(node), id }] };
    const at = clip.positions[node.id];
    if (at) next = setPosition(next, id, at.x + offset, at.y + offset);
  }
  next = {
    ...next,
    edges: [...next.edges, ...clip.edges.map((e) => ({ ...clone(e), from: map.get(e.from)!, to: map.get(e.to)! }))],
  };
  return { def: next, ids: [...map.values()] };
}

/** Agrega una nota adhesiva. */
export function addNote(def: Workflow, x: number, y: number, text = ''): { def: Workflow; id: string } {
  const id = freeId(def, 'nota');
  return { def: withUi(def, (current) => ({ ...current, notes: [...(current.notes ?? []), { id, text, x, y }] })), id };
}

/** Cambia el texto o la posición de una nota. */
export function patchNote(def: Workflow, id: string, patch: Partial<Note>): Workflow {
  return withUi(def, (current) => ({ ...current, notes: (current.notes ?? []).map((n) => (n.id === id ? { ...n, ...patch } : n)) }));
}

/** Entradas del workflow como filas editables (de su JSON Schema). */
export interface InputRow { name: string; type: string; default: string; description: string; required: boolean }

export function inputRows(def: Workflow): InputRow[] {
  const schema = (def.inputs ?? {}) as { properties?: Record<string, Record<string, Json>>; required?: string[] };
  return Object.entries(schema.properties ?? {}).map(([name, spec]) => ({
    name,
    type: String(spec.type ?? 'string'),
    default: spec.default === undefined ? '' : typeof spec.default === 'string' ? spec.default : JSON.stringify(spec.default),
    description: String(spec.description ?? ''),
    required: (schema.required ?? []).includes(name),
  }));
}

/** Filas → JSON Schema `inputs` (vacío si no hay filas). */
export function inputsSchema(rows: InputRow[]): Json {
  const clean = rows.filter((r) => /^[A-Za-z_][A-Za-z0-9_]*$/.test(r.name));
  if (!clean.length) return {};
  const properties: Record<string, Json> = {};
  for (const row of clean) {
    const spec: Record<string, Json> = { type: row.type };
    if (row.description) spec.description = row.description;
    if (row.default !== '') {
      if (row.type === 'number' || row.type === 'integer') spec.default = Number(row.default);
      else if (row.type === 'boolean') spec.default = row.default === 'true';
      else spec.default = row.default;
    }
    properties[row.name] = spec;
  }
  const required = clean.filter((r) => r.required).map((r) => r.name);
  return { type: 'object', properties, ...(required.length ? { required } : {}) };
}

/** Nodo (o disparador `t:<id>`) al que apunta una ruta JSON de validación, si se puede saber. */
export function issueTarget(def: Workflow, path: string): string | null {
  const node = /^\/nodes\/(\d+)/.exec(path);
  if (node) return def.nodes[Number(node[1])]?.id ?? null;
  const trigger = /^\/triggers\/(\d+)/.exec(path);
  if (trigger) {
    const found = def.triggers[Number(trigger[1])];
    return found ? `t:${found.id}` : null;
  }
  const edge = /^\/edges\/(\d+)/.exec(path);
  if (edge) return def.edges[Number(edge[1])]?.from ?? null;
  return null;
}

/** Ancestros de un nodo (los que corren antes), en orden de descubrimiento. */
export function ancestors(def: Workflow, id: string): string[] {
  const found: string[] = [];
  const stack = [id];
  while (stack.length) {
    const at = stack.pop()!;
    for (const edge of def.edges) {
      if (edge.to === at && !found.includes(edge.from)) {
        found.push(edge.from);
        stack.push(edge.from);
      }
    }
  }
  return found;
}

/** Candidatos de autocompletado para expresiones de un nodo: `nodes.*`, `inputs.*`, `vars.*`, `trigger.*`. */
export function suggestions(def: Workflow, nodeId: string | null): string[] {
  const list: string[] = ['trigger.kind', 'trigger.value', 'trigger.previous'];
  for (const row of inputRows(def)) list.push(`inputs.${row.name}`);
  const before = nodeId ? ancestors(def, nodeId) : def.nodes.map((n) => n.id);
  for (const id of before) {
    if (def.nodes.some((n) => n.id === id)) list.push(`nodes.${id}.output`);
  }
  for (const node of def.nodes) {
    if (base(node.type) === 'var.set') {
      const name = (node.params as { name?: unknown } | null)?.name;
      if (typeof name === 'string' && name) list.push(`vars.${name}`);
    }
  }
  return list;
}

/** Valor de una ruta `nodes.x.output.a.b` o `inputs.x` sobre una traza, si es solo una ruta. */
export function resolvePath(path: string, scope: { nodes: Record<string, Json>; inputs: Json; trigger: Json }): Json | undefined {
  const parts = path.trim().split('.');
  const root = parts.shift();
  let cursor: Json = root === 'nodes' ? scope.nodes : root === 'inputs' ? scope.inputs : root === 'trigger' ? scope.trigger : undefined;
  if (cursor === undefined) return undefined;
  for (const part of parts) {
    if (cursor === null || typeof cursor !== 'object') return undefined;
    cursor = (cursor as Record<string, Json>)[part];
    if (cursor === undefined) return undefined;
  }
  return cursor;
}

/** Cambios entre dos definiciones, para el diff visual. */
export interface Diff {
  addedNodes: string[];
  removedNodes: string[];
  changedNodes: Array<{ id: string; fields: Array<{ path: string; before: Json; after: Json }> }>;
  addedEdges: string[];
  removedEdges: string[];
  triggers: { added: string[]; removed: string[]; changed: string[] };
  permissions: string[];
  meta: string[];
}

const edgeKey = (e: Edge) => `${e.from}${e.port ? `:${e.port}` : ''} → ${e.to}${e.when !== 'success' ? ` (${e.when})` : ''}`;

function flat(value: Json, prefix = ''): Record<string, Json> {
  if (value === null || typeof value !== 'object') return { [prefix]: value };
  const out: Record<string, Json> = {};
  const entries = Array.isArray(value) ? value.map((v, i) => [String(i), v] as const) : Object.entries(value as Record<string, Json>);
  if (!entries.length) return { [prefix]: value };
  for (const [key, child] of entries) Object.assign(out, flat(child, prefix ? `${prefix}.${key}` : key));
  return out;
}

/** Diferencias de parámetros y campos entre dos valores, como lista `ruta: antes → después`. */
export function fieldChanges(before: Json, after: Json): Array<{ path: string; before: Json; after: Json }> {
  const a = flat(before);
  const b = flat(after);
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
  const result: Array<{ path: string; before: Json; after: Json }> = [];
  for (const key of keys) {
    if (JSON.stringify(a[key]) !== JSON.stringify(b[key])) result.push({ path: key, before: a[key], after: b[key] });
  }
  return result.sort((x, y) => x.path.localeCompare(y.path));
}

/** Compara `before` con `after`. La posición y las notas (`ui`) no cuentan: no son contenido. */
export function diffDefinitions(before: Workflow, after: Workflow): Diff {
  const old = new Map(before.nodes.map((n) => [n.id, n]));
  const next = new Map(after.nodes.map((n) => [n.id, n]));
  const changedNodes: Diff['changedNodes'] = [];
  for (const [id, node] of next) {
    const prior = old.get(id);
    if (!prior) continue;
    const fields = fieldChanges(
      { type: prior.type, params: prior.params, timeout: prior.timeout, retry: prior.retry, on_error: prior.on_error, note: prior.note },
      { type: node.type, params: node.params, timeout: node.timeout, retry: node.retry, on_error: node.on_error, note: node.note },
    );
    if (fields.length) changedNodes.push({ id, fields });
  }
  const oldEdges = new Set(before.edges.map(edgeKey));
  const newEdges = new Set(after.edges.map(edgeKey));
  const oldTriggers = new Map(before.triggers.map((t) => [t.id, t]));
  const newTriggers = new Map(after.triggers.map((t) => [t.id, t]));
  const grants = (w: Workflow) =>
    flat({
      fs: w.permissions.fs, net: w.permissions.net, mcp: w.permissions.mcp, llm: w.permissions.llm,
      clipboard: w.permissions.clipboard, apps: w.permissions.apps, mcp_resources: w.permissions.mcp_resources,
    });
  const gb = grants(before);
  const ga = grants(after);
  const permissions = [...new Set([...Object.keys(gb), ...Object.keys(ga)])]
    .filter((key) => JSON.stringify(gb[key]) !== JSON.stringify(ga[key]))
    .sort()
    .map((key) => `${key}: ${JSON.stringify(gb[key] ?? null)} → ${JSON.stringify(ga[key] ?? null)}`);
  const meta: string[] = [];
  if (before.name !== after.name) meta.push(`nombre: «${before.name}» → «${after.name}»`);
  if (before.description !== after.description) meta.push('descripción');
  if (JSON.stringify(before.inputs) !== JSON.stringify(after.inputs)) meta.push('entradas');
  if (JSON.stringify(before.concurrency) !== JSON.stringify(after.concurrency)) meta.push('concurrencia');
  return {
    addedNodes: [...next.keys()].filter((id) => !old.has(id)),
    removedNodes: [...old.keys()].filter((id) => !next.has(id)),
    changedNodes,
    addedEdges: [...newEdges].filter((e) => !oldEdges.has(e)),
    removedEdges: [...oldEdges].filter((e) => !newEdges.has(e)),
    triggers: {
      added: [...newTriggers.keys()].filter((id) => !oldTriggers.has(id)),
      removed: [...oldTriggers.keys()].filter((id) => !newTriggers.has(id)),
      changed: [...newTriggers.keys()].filter(
        (id) => oldTriggers.has(id) && JSON.stringify(oldTriggers.get(id)) !== JSON.stringify(newTriggers.get(id)),
      ),
    },
    permissions,
    meta,
  };
}

/** ¿El diff no tiene ningún cambio? */
export function isEmptyDiff(diff: Diff): boolean {
  return (
    !diff.addedNodes.length && !diff.removedNodes.length && !diff.changedNodes.length && !diff.addedEdges.length &&
    !diff.removedEdges.length && !diff.triggers.added.length && !diff.triggers.removed.length &&
    !diff.triggers.changed.length && !diff.permissions.length && !diff.meta.length
  );
}

/** `raíz.nombre`, con `.output` aparte para saber si se lee la salida de un paso. */
const REF = /(?<![\w.])(nodes|inputs|vars|state|trigger|loop)\.([A-Za-z_][\w-]*)(\.output\b)?/g;

/** Aplica `change` al código de `params`: el interior de `{{ }}` / `{% %}`, o el texto
 * entero si el parámetro es una expresión. El texto suelto no se toca. */
function rewriteRefs(node: Node, catalog: Map<string, ComponentSpec>, change: (code: string) => string): Node {
  const expressions = catalog.get(base(node.type))?.expression_params ?? [];
  const walk = (value: unknown, dotted: string): unknown => {
    if (typeof value === 'string') {
      return expressions.includes(dotted) ? change(value) : value.replace(/\{\{[\s\S]*?\}\}|\{%[\s\S]*?%\}/g, change);
    }
    if (Array.isArray(value)) return value.map((item) => walk(item, dotted));
    if (value && typeof value === 'object') {
      return Object.fromEntries(Object.entries(value).map(([key, child]) => [key, walk(child, dotted ? `${dotted}.${key}` : key)]));
    }
    return value;
  };
  return { ...clone(node), params: walk(node.params, '') as never };
}

/**
 * Qué salidas de una traza se pueden reutilizar al «reejecutar desde `from`»: las de
 * ancestros que corrieron bien, no quedaron recortadas y no cambiaron (ni ellos ni
 * nada de lo que tienen antes) respecto de `ran`, la definición que produjo la traza.
 * Las demás se vuelven a ejecutar.
 */
export function reusableOutputs(
  def: Workflow,
  ran: Workflow,
  steps: { node_id: string; path: string; state: string; output: unknown }[],
  from: string,
): Record<string, unknown> {
  const same = (id: string) => {
    const shape = (w: Workflow) => {
      const node = w.nodes.find((n) => n.id === id);
      return JSON.stringify([node?.type, node?.params, w.edges.filter((e) => e.to === id).map(edgeKey).sort()]);
    };
    return shape(def) === shape(ran);
  };
  const out: Record<string, unknown> = {};
  const before = new Set(ancestors(def, from));
  for (const step of steps) {
    const id = step.node_id;
    if (!before.has(id) || step.path !== id || (step.state !== 'completed' && step.state !== 'reused')) continue;
    if ((step.output as { _truncated?: unknown } | null)?._truncated) continue;
    if (same(id) && ancestors(def, id).every(same)) out[id] = step.output;
  }
  return out;
}

/**
 * Extrae los nodos elegidos a un workflow nuevo y los reemplaza por un `flow.sub_workflow`.
 * Vale solo si el grupo tiene una única entrada desde afuera (o ninguna) y una única salida
 * hacia afuera (o ninguna); si no, devuelve la razón (clave `wf.extract.*`).
 *
 * Los datos que cruzan el borde se reescriben: lo que el grupo lee de afuera
 * (`inputs.*`, `nodes.x.output`) pasa a ser una entrada del hijo, y lo que
 * afuera se lee del paso de salida pasa a leerse de la llamada. Cualquier otro
 * cruce (variables, estado, disparador, bucle, un paso interno) se rechaza con
 * `wf.extract.refs`. `catalog` dice qué parámetros son expresiones sin llaves.
 */
export function extractToSub(
  def: Workflow,
  ids: string[],
  subId: string,
  subName: string,
  catalog: Map<string, ComponentSpec> = new Map(),
): { parent: Workflow; sub: Workflow; call: string } | { error: string } {
  const group = new Set(ids.filter((id) => def.nodes.some((n) => n.id === id)));
  if (group.size < 2) return { error: 'wf.extract.few' };
  const incoming = def.edges.filter((e) => !group.has(e.from) && group.has(e.to));
  const outgoing = def.edges.filter((e) => group.has(e.from) && !group.has(e.to));
  if (new Set(incoming.map((e) => e.to)).size > 1) return { error: 'wf.extract.entries' };
  if (new Set(outgoing.map((e) => e.from)).size > 1) return { error: 'wf.extract.exits' };
  const call = freeId(def, 'llamar');
  const inside = def.nodes.filter((n) => group.has(n.id));
  // El hijo devuelve la salida de su último paso: el de la arista de salida o el único sin sucesores.
  const sinks = inside.filter((n) => !def.edges.some((e) => e.from === n.id && group.has(e.to)));
  const exit = outgoing[0]?.from ?? (sinks.length === 1 ? sinks[0].id : null);
  const passed = new Map<string, string>();
  let blocked = false;
  const uses = (type: string, ids: (id: string) => boolean) => def.nodes.some((n) => ids(n.id) && base(n.type).startsWith(type));
  if (uses('state.', (id) => group.has(id))) blocked = true;
  if (uses('var.', (id) => group.has(id)) && uses('var.', (id) => !group.has(id))) blocked = true;
  const nodes = inside.map((node) => {
    const named = (node.params as { name?: unknown } | null)?.name;
    if (base(node.type) === 'param' && typeof named === 'string') passed.set(named, `{{ inputs.${named} }}`);
    return rewriteRefs(node, catalog, (code) => code.replace(REF, (whole, root: string, name: string, output?: string) => {
      if (root === 'inputs') passed.set(name, `{{ inputs.${name} }}`);
      else if (root === 'nodes') {
        if (group.has(name)) return whole;
        if (!output) blocked = true;
        else {
          passed.set(`${name}_output`, `{{ nodes.${name}.output }}`);
          return `inputs.${name}_output`;
        }
      } else if (root !== 'vars') blocked = true;
      else if (uses('var.', (id) => !group.has(id))) blocked = true;
      return whole;
    }));
  });
  const outside = def.nodes.filter((n) => !group.has(n.id)).map((node) =>
    rewriteRefs(node, catalog, (code) => code.replace(REF, (whole, root: string, name: string, output?: string) => {
      if (root !== 'nodes' || !group.has(name)) return whole;
      if (name !== exit || !output) {
        blocked = true;
        return whole;
      }
      return `nodes.${call}.output`;
    })));
  if (blocked) return { error: 'wf.extract.refs' };
  const sub: Workflow = {
    ...clone(def),
    id: subId,
    name: subName,
    description: '',
    inputs: (passed.size ? { type: 'object', properties: Object.fromEntries([...passed.keys()].map((name) => [name, {}])) } : {}) as Workflow['inputs'],
    outputs: {},
    triggers: [{ id: 'llamado', type: 'trigger.agent', params: {} as never }],
    nodes: clone(nodes),
    edges: clone(def.edges.filter((e) => group.has(e.from) && group.has(e.to))),
    ui: {},
  };
  const callNode: Node = {
    id: call, type: 'flow.sub_workflow', params: { workflow: subId, ...(passed.size ? { inputs: Object.fromEntries(passed) } : {}) } as never, timeout: null, retry: null, on_error: 'fail', note: null,
  };
  const pos = positions(def);
  const first = nodes.find((n) => pos[n.id]);
  let parent: Workflow = {
    ...clone(def),
    nodes: [...outside, callNode],
    edges: [
      ...def.edges.filter((e) => !group.has(e.from) && !group.has(e.to)),
      ...incoming.map((e) => ({ ...clone(e), to: call })),
      ...outgoing.map((e) => ({ ...clone(e), from: call, port: null })),
    ],
  };
  parent = withUi(parent, (current) => {
    const kept = { ...current.positions };
    for (const id of group) delete kept[id];
    if (first) kept[call] = pos[first.id];
    return { ...current, positions: kept };
  });
  return { parent, sub, call };
}

/** Marca de un nodo en el diff visual. */
export type DiffMark = 'added' | 'changed' | 'removed';

/**
 * Un solo grafo con lo nuevo y lo quitado para dibujar el diff: los nodos y aristas de `after`
 * más los de `before` que ya no están, y las marcas por id de lienzo (`t:<id>` para disparadores).
 */
export function mergeForDiff(before: Workflow, after: Workflow): { merged: Workflow; marks: Map<string, DiffMark> } {
  const diff = diffDefinitions(before, after);
  const marks = new Map<string, DiffMark>();
  for (const id of diff.addedNodes) marks.set(id, 'added');
  for (const id of diff.removedNodes) marks.set(id, 'removed');
  for (const { id } of diff.changedNodes) marks.set(id, 'changed');
  for (const id of diff.triggers.added) marks.set(`t:${id}`, 'added');
  for (const id of diff.triggers.removed) marks.set(`t:${id}`, 'removed');
  for (const id of diff.triggers.changed) marks.set(`t:${id}`, 'changed');
  const keyed = new Set(after.edges.map(edgeKey));
  const merged: Workflow = {
    ...clone(after),
    nodes: [...clone(after.nodes), ...clone(before.nodes.filter((n) => diff.removedNodes.includes(n.id)))],
    triggers: [...clone(after.triggers), ...clone(before.triggers.filter((t) => diff.triggers.removed.includes(t.id)))],
    edges: [...clone(after.edges), ...clone(before.edges.filter((e) => !keyed.has(edgeKey(e))))],
    ui: { positions: { ...positions(before), ...positions(after) }, notes: [] } as never,
  };
  return { merged, marks };
}
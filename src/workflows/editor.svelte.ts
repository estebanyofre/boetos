/**
 * Estado del editor de workflows (TK #58): la definición en edición, el historial
 * para deshacer y rehacer, el JSON sin aplicar, las salidas fijadas y el guardado. La selección es
 * una sola, `wf.selection`, para que lo resaltado sea lo que se inspecciona, copia y borra.
 *
 * La verdad sigue siendo la definición guardada: aquí vive un borrador local que
 * `save` convierte en versión nueva (que vuelve a `draft` y exige aprobación).
 */
import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
import type { Issue } from '../shared/workflow-ipc/Issue';
import type { Workflow } from '../shared/workflow-ipc/Workflow';
import * as api from './api';
import {
  addComponent, ancestors, type Clip, connect, copyItems, disconnect, extractToSub, freeId, reusableOutputs, notes, pasteItems, patchNode,
  patchNote, positions, removeItems, setPosition, addNote,
} from './edit';
import { buildFlow } from './graph';
import { autoLayout } from './layout';
import { open, refresh, wf } from './store.svelte';

const HISTORY_LIMIT = 100;
const SCHEMA = 'boetos.workflow/v1';

export const ed = $state({
  /** Hay un borrador en edición. */
  on: false,
  def: null as Workflow | null,
  /** Id del workflow en el host al empezar; `null` si es nuevo y aún no se guardó. */
  savedId: null as string | null,
  dirty: false,
  issues: [] as Issue[],
  /** Texto escrito en la vista JSON y todavía sin aplicar; `null` si no hay. */
  json: null as string | null,
  /** Por qué no se pudo aplicar `json`: clave `wf.` o el mensaje del lector. */
  jsonError: null as string | null,
  /** Salidas fijadas por nodo, solo para ensayos en seco. */
  pins: {} as Record<string, unknown>,
  past: [] as string[],
  future: [] as string[],
  clip: null as Clip | null,
  /** Diálogo de «esta edición amplía permisos». */
  widening: false,
  /** Paleta abierta: dónde insertar y, si vino de soltar un cable, desde qué puerto. */
  palette: null as null | { x: number; y: number; from: string | null; port: string | null },
  message: null as string | null,
  busy: false,
});

let validating: ReturnType<typeof setTimeout> | undefined;
/** Cambia con cada edición: lo que vuelve del host para una anterior no cuenta. */
let revision = 0;

const catalog = (): Map<string, ComponentSpec> => wf.catalog;

/** Definición en blanco con un disparador manual. */
export function blank(id: string, name: string): Workflow {
  return {
    schema: SCHEMA, id, name, description: '', inputs: {}, outputs: {},
    triggers: [{ id: 'manual', type: 'trigger.manual', params: {} }],
    concurrency: { mode: 'single', max: 1 }, nodes: [], edges: [],
    permissions: { fs: { read: [], write: [] }, net: [], mcp: [], llm: { max_tokens_per_run: 0 } },
    ui: {},
  } as unknown as Workflow;
}

function scheduleValidation() {
  clearTimeout(validating);
  validating = setTimeout(() => void validateNow(), 300);
}

/** Valida el borrador contra el catálogo del host. */
export async function validateNow() {
  if (!ed.def) return;
  const seen = revision;
  try {
    const view = await api.manage({ action: 'validate', definition: ed.def as never });
    if (view.kind === 'issues' && seen === revision) ed.issues = view.issues;
  } catch (error) {
    if (seen === revision) ed.message = String(error);
  }
}

/** Da posición a lo que no la tenga, para que el lienzo editable parta de un layout estable. */
async function seedPositions(def: Workflow): Promise<Workflow> {
  const flow = buildFlow(def, catalog(), null);
  const have = positions(def);
  const keep = new Set(flow.nodes.filter((n) => have[n.data.isTrigger ? n.id : n.id]).map((n) => n.id));
  if (keep.size === flow.nodes.length) return def;
  const laid = await autoLayout(flow, keep);
  let next = def;
  for (const node of laid.nodes) if (!keep.has(node.id)) next = setPosition(next, node.id, Math.round(node.position.x), Math.round(node.position.y));
  return next;
}

/** Empieza a editar una definición (la de un workflow guardado o una nueva). */
export async function startEdit(def: Workflow, savedId: string | null) {
  ed.def = await seedPositions(JSON.parse(JSON.stringify(def)) as Workflow);
  revision++;
  ed.savedId = savedId;
  ed.on = true;
  ed.dirty = savedId === null;
  ed.past = [];
  ed.future = [];
  ed.json = ed.jsonError = null;
  wf.selection = [];
  ed.pins = {};
  ed.widening = false;
  ed.message = null;
  await validateNow();
}

/** Deja de editar y descarta lo no guardado. */
export function stopEdit() {
  revision++;
  ed.on = false;
  ed.def = null;
  ed.dirty = false;
  ed.issues = [];
  ed.json = ed.jsonError = null;
  wf.selection = [];
  ed.palette = null;
  ed.past = [];
  ed.future = [];
}

/** Hay algo que se perdería al cerrar: cambios sin guardar o JSON sin aplicar. */
export const pending = () => ed.dirty || ed.json !== null;

/**
 * Aplica el JSON escrito a mano, si lo hay. Todo cambio y el guardado pasan antes por acá, así
 * nada lo pisa. `false` si no se puede leer: el texto queda y se muestra el motivo.
 */
export function flushJson(): boolean {
  const text = ed.json;
  if (text === null) return true;
  ed.json = null;
  const error = replaceFromJson(text);
  if (error === null) return true;
  ed.json = text;
  ed.jsonError = error;
  wf.view = 'json';
  return false;
}

/** Quita de la selección lo que ya no está en la definición. */
function pruneSelection() {
  if (!ed.def) return;
  const present = new Set([
    ...ed.def.nodes.map((n) => n.id), ...ed.def.triggers.map((t) => `t:${t.id}`), ...notes(ed.def).map((n) => n.id),
  ]);
  if (wf.selection.some((id) => !present.has(id))) wf.selection = wf.selection.filter((id) => present.has(id));
}

/** Aplica un cambio guardando el estado anterior para deshacer. */
export function mutate(change: (def: Workflow) => Workflow) {
  if (!ed.def || !flushJson()) return;
  ed.past = [...ed.past.slice(-(HISTORY_LIMIT - 1)), JSON.stringify(ed.def)];
  ed.future = [];
  ed.def = change(ed.def);
  ed.dirty = true;
  revision++;
  scheduleValidation();
}

export function undo() {
  if (!flushJson()) return;
  const last = ed.past.at(-1);
  if (last === undefined || !ed.def) return;
  ed.future = [JSON.stringify(ed.def), ...ed.future];
  ed.past = ed.past.slice(0, -1);
  ed.def = JSON.parse(last) as Workflow;
  pruneSelection();
  ed.dirty = true;
  revision++;
  scheduleValidation();
}

export function redo() {
  if (!flushJson()) return;
  const next = ed.future[0];
  if (next === undefined || !ed.def) return;
  ed.past = [...ed.past, JSON.stringify(ed.def)];
  ed.future = ed.future.slice(1);
  ed.def = JSON.parse(next) as Workflow;
  pruneSelection();
  ed.dirty = true;
  revision++;
  scheduleValidation();
}

/** Inserta un componente en `at` y, si vino de soltar un cable, lo conecta. Devuelve su id de lienzo. */
export function insert(spec: ComponentSpec, at: { x: number; y: number }, from: string | null = null, port: string | null = null) {
  let created = '';
  mutate((def) => {
    const result = addComponent(def, spec, at);
    created = spec.category === 'trigger' ? `t:${result.id}` : result.id;
    return from && spec.category !== 'trigger' ? connect(result.def, from, port, result.id) : result.def;
  });
  wf.selection = [created];
  return created;
}

export function link(from: string, port: string | null, to: string, when: 'success' | 'error' | 'always' = 'success') {
  mutate((def) => connect(def, from, port, to, when));
}

export function unlink(from: string, port: string | null, to: string) {
  mutate((def) => disconnect(def, from, port, to));
}

export function removeSelection() {
  if (!wf.selection.length) return;
  const gone = [...wf.selection];
  mutate((def) => removeItems(def, gone));
  pruneSelection();
}

/** Guarda en un solo paso dónde quedó cada elemento movido (ids del lienzo); lo que no cambió no cuenta. */
export function move(moves: { id: string; x: number; y: number }[]) {
  if (!ed.def) return;
  const placed = positions(ed.def);
  const stickies = new Map(notes(ed.def).map((note) => [`note:${note.id}`, note]));
  const changed = moves
    .map(({ id, x, y }) => ({ id, x: Math.round(x), y: Math.round(y) }))
    .filter(({ id, x, y }) => {
      const at = id.startsWith('note:') ? stickies.get(id) : placed[id];
      return !at || Math.round(at.x) !== x || Math.round(at.y) !== y;
    });
  if (!changed.length) return;
  mutate((def) => changed.reduce(
    (next, { id, x, y }) => (id.startsWith('note:') ? patchNote(next, id.slice(5), { x, y }) : setPosition(next, id, x, y)),
    def,
  ));
}

export function copySelection() {
  if (flushJson() && ed.def && wf.selection.length) ed.clip = copyItems(ed.def, wf.selection);
}

export function pasteClipboard() {
  const clip = ed.clip;
  if (!clip || !clip.nodes.length) return;
  let ids: string[] = [];
  mutate((def) => {
    const result = pasteItems(def, clip);
    ids = result.ids;
    return result.def;
  });
  wf.selection = ids;
}

export function addStickyNote(x: number, y: number) {
  mutate((def) => addNote(def, x, y, '').def);
}

export const noteList = () => (ed.def ? notes(ed.def) : []);

export function renameNode(id: string, note: string) {
  mutate((def) => patchNode(def, id, { note: note || null }));
}

/** Agrupa los nodos elegidos en un workflow nuevo, que se guarda como borrador, y los reemplaza por una llamada. */
export async function extractSelection(name: string): Promise<boolean> {
  if (!flushJson() || !ed.def) return false;
  const subId = freeId({ ...ed.def, nodes: [], triggers: [] } as Workflow, name.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '') || 'grupo');
  const taken = new Set(wf.list.map((item) => item.id));
  let finalId = subId;
  for (let i = 2; taken.has(finalId); i++) finalId = `${subId}_${i}`;
  const result = extractToSub(ed.def, wf.selection, finalId, name, wf.catalog);
  if ('error' in result) {
    ed.message = result.error;
    return false;
  }
  try {
    await api.manage({ action: 'save', definition: result.sub as never, confirm_widening: false });
  } catch (error) {
    ed.message = String(error);
    return false;
  }
  mutate(() => result.parent);
  wf.selection = [result.call];
  return true;
}

/**
 * Guarda la definición como versión nueva (borrador). Con `confirm` acepta ampliar permisos. Lo que
 * se edite mientras se guarda sigue pendiente. `false` si falló o ya se estaba guardando.
 */
export async function save(confirm = false): Promise<boolean> {
  if (ed.busy || !flushJson()) return false;
  const def = ed.def;
  if (!def) return false;
  const saved = revision;
  ed.busy = true;
  try {
    await api.manage({ action: 'save', definition: def as never, confirm_widening: confirm });
    if (ed.def?.id === def.id) {
      ed.savedId = def.id;
      // Uno nuevo o duplicado pasa a ser el abierto: sus ensayos se ven en la traza.
      if (wf.stack.at(-1) !== def.id) {
        wf.stack = [def.id];
        wf.runId = null;
      }
    }
    if (saved === revision) ed.dirty = false;
    ed.widening = false;
    ed.message = null;
    await refresh();
    return true;
  } catch (error) {
    if (String(error) === 'widens_permissions') ed.widening = true;
    else ed.message = String(error);
    return false;
  } finally {
    ed.busy = false;
  }
}

/** Guarda y confirma que no quedó nada sin guardar, para poder dejar de editar sin perder cambios. */
export async function saveAll(): Promise<boolean> {
  if (!(await save())) return false;
  if (pending()) ed.message = 'wf.stillEditing';
  return !pending();
}

/** Guarda y abre el workflow en modo lectura. */
export async function saveAndClose() {
  const id = ed.def?.id;
  if (await saveAll()) {
    stopEdit();
    if (id) await open(id);
  }
}

// ---- Fijar salidas y ensayos ----

export function pin(nodeId: string, value: unknown) {
  ed.pins = { ...ed.pins, [nodeId]: value };
}

export function unpin(nodeId: string) {
  const { [nodeId]: _gone, ...rest } = ed.pins;
  ed.pins = rest;
}

/**
 * Ensayo en seco del borrador (se guarda antes: el motor corre definiciones guardadas).
 * `until` termina en ese nodo; `from` reutiliza las salidas de los ancestros que no cambiaron
 * desde la traza elegida (ver `reusableOutputs`) y vuelve a correr el resto.
 */
export async function rehearse(options: { until?: string; from?: string } = {}) {
  if (!ed.def) return;
  if (ed.json !== null) {
    if (!flushJson()) return;
    await validateNow();
  }
  if (ed.issues.length) {
    ed.message = 'wf.rehearse.invalid';
    return;
  }
  const def = ed.def;
  if (!(await save(false))) return;
  const pinned: Record<string, unknown> = {};
  try {
    if (options.from && wf.runDetail) {
      const view = await api.manage({ action: 'version', id: def.id, version: wf.runDetail.run.version });
      if (view.kind === 'version_definition') {
        Object.assign(pinned, reusableOutputs(def, view.definition, wf.runDetail.steps, options.from));
      }
    }
    Object.assign(pinned, ed.pins);
    const started = await api.run({
      workflow_id: def.id, inputs: {} as never, dry_run: true, pinned: pinned as never, resume_from: null, until: options.until ?? null,
    });
    wf.runId = started.run_id;
    ed.message = null;
  } catch (error) {
    ed.message = String(error);
  }
}

/** Reemplaza todo el borrador por una definición pegada en la vista JSON; devuelve los problemas si no se pudo leer. */
export function replaceFromJson(text: string): string | null {
  try {
    const value = JSON.parse(text) as Workflow;
    if (!value || typeof value !== 'object' || typeof value.id !== 'string' || !Array.isArray(value.nodes)) return 'wf.json.shape';
    mutate(() => value);
    pruneSelection();
    ed.jsonError = null;
    return null;
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

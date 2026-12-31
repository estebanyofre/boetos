/**
 * Estado de la ventana de workflows (TK #57).
 *
 * Protocolo de eventos: el host avisa `workflow_changed` (sin datos) cuando
 * cambia una definición o el historial. Es una invalidación, así que no hay
 * secuencia que perder: se suscribe antes de la primera lectura y ante cada
 * aviso (agrupados en una ráfaga) se vuelve a leer lo que se está mirando.
 */
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
import type { Issue } from '../shared/workflow-ipc/Issue';
import type { RunRecord } from '../shared/workflow-ipc/RunRecord';
import type { SchedulerConfig } from '../shared/workflow-ipc/SchedulerConfig';
import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
import type { WorkflowRecord } from '../shared/workflow-ipc/WorkflowRecord';
import type { WorkflowSummary } from '../shared/workflow-ipc/WorkflowSummary';
import type { WorkflowTriggerView } from '../shared/workflow-ipc/WorkflowTriggerView';
import type { WorkflowVersionInfo } from '../shared/workflow-ipc/WorkflowVersionInfo';
import type { WorkflowLatestRun, WorkflowSummaryView } from '../shared/ipc.generated';
import type { Workflow } from '../shared/workflow-ipc/Workflow';
import * as api from './api';
import { baseType } from './graph';

export type ViewMode = 'canvas' | 'steps' | 'json';

interface Detail {
  record: WorkflowRecord;
  issues: Issue[];
  summary: WorkflowSummaryView;
  versions: WorkflowVersionInfo[];
  /** Cambio propuesto por el agente que espera en una tarjeta del chat. */
  proposed?: { definition: Workflow; summary: WorkflowSummaryView } | null;
}

export const wf = $state({
  ready: false,
  list: [] as WorkflowSummary[],
  catalog: new Map<string, ComponentSpec>(),
  triggers: [] as WorkflowTriggerView[],
  config: null as SchedulerConfig | null,
  /** Último run de cada workflow, para la lista. */
  lastRun: {} as Record<string, WorkflowLatestRun | undefined>,
  /** Pila de ids abiertos: el último es el que se ve; los anteriores, de donde se entró. */
  stack: [] as string[],
  detail: null as Detail | null,
  runs: [] as RunRecord[],
  runId: null as string | null,
  runDetail: null as { run: RunRecord; steps: StepRecord[] } | null,
  /** Ids elegidos en el lienzo o la lista de pasos (varios con Mayús o Ctrl). */
  selection: [] as string[],
  /** Comparación con otra versión (diff visual). */
  cmp: null as { version: number; definition: Workflow } | null,
  /** Se mira el cambio que propuso el agente (`detail.proposed`), comparado con la versión actual. */
  proposal: false,
  /** Versión por restaurar que amplía permisos y espera confirmación. */
  widenRestore: null as number | null,
  /** Disparadores de cada workflow, para mostrarlos en la lista. */
  defTriggers: {} as Record<string, { type: string; params?: unknown }[]>,
  view: 'canvas' as ViewMode,
  /** Falla de la última acción: queda hasta la siguiente o hasta cerrarla. */
  error: null as string | null,
  /** Falla al leer: se va sola cuando una lectura sale bien. */
  loadError: null as string | null,
  busy: false,
  grants: null as { id: string; version: number; tools: string[] } | null,
});

/** El workflow que se está viendo. */
export const currentId = () => wf.stack.at(-1) ?? null;

const textOf = (error: unknown) => (typeof error === 'string' ? error : error instanceof Error ? error.message : String(error));

function fail(error: unknown) {
  wf.error = textOf(error);
}

/** Número de cada lectura: una respuesta que llega tarde no pisa lo que se pidió después. */
let listTurn = 0;
let detailTurn = 0;
let visible = true;
let deferredProposal: string | undefined;

/** Lista, planificador y último run de cada workflow. */
async function loadList() {
  const turn = ++listTurn;
  const [view, sched] = await Promise.all([api.manage({ action: 'list' }), api.scheduler()]);
  if (turn !== listTurn) return;
  if (view.kind === 'list') {
    wf.list = view.workflows;
    wf.defTriggers = view.triggers ?? {};
    wf.lastRun = view.last_runs ?? {};
  }
  wf.triggers = sched.triggers;
  wf.config = sched.config;
}

async function loadCatalog() {
  const view = await api.manage({ action: 'catalog' });
  if (view.kind === 'catalog') {
    wf.catalog = new Map(view.components.map((spec) => [baseType(spec.type), spec]));
  }
}

/** Definición, historial y, si hay uno elegido, la traza del workflow abierto. */
async function loadDetail() {
  if (!visible) return;
  const turn = ++detailTurn;
  const id = currentId();
  if (wf.detail?.record.id !== id) {
    // Mientras carga otro no se puede actuar sobre el anterior.
    wf.detail = null;
    wf.runs = [];
    wf.runDetail = null;
  }
  if (!id) return;
  try {
    const view = await api.manage({ action: 'describe', id });
    if (turn !== detailTurn) return;
    if (view.kind === 'detail') {
      wf.detail = view;
      // Ya se decidió o venció: vuelve la versión actual.
      if (!view.proposed && wf.proposal) clearCompare();
    }
    const history = await api.runs(id);
    if (turn !== detailTurn) return;
    wf.runs = history.kind === 'list' ? history.runs : [];
    if (wf.runId && !wf.runs.some((run) => run.id === wf.runId)) wf.runId = null;
    if (!wf.runId) {
      wf.runDetail = null;
      return;
    }
    const detail = await api.runs(id, wf.runId);
    if (turn === detailTurn) wf.runDetail = detail.kind === 'detail' ? { run: detail.run, steps: detail.steps } : null;
  } catch (error) {
    if (turn !== detailTurn) return;
    if (textOf(error) !== 'not_found') throw error;
    // Borrado desde otro lado: se vuelve a la lista.
    wf.detail = null;
    wf.stack = [];
    fail(error);
  }
}

/** Lee el detalle y deja el error a la vista si falla. */
async function showDetail() {
  try {
    await loadDetail();
    wf.loadError = null;
  } catch (error) {
    wf.loadError = textOf(error);
  }
}

/** Relee todo lo visible. Seguro de llamar en ráfaga. */
export async function refresh() {
  if (!visible) return;
  try {
    await Promise.all([loadList(), loadDetail()]);
    if (visible && deferredProposal && wf.detail?.record.id === deferredProposal) {
      deferredProposal = undefined;
      seeProposal();
    }
    wf.loadError = null;
  } catch (error) {
    wf.loadError = textOf(error);
  }
}

let pending: ReturnType<typeof setTimeout> | undefined;
function scheduleRefresh() {
  clearTimeout(pending);
  if (visible) pending = setTimeout(() => void refresh(), 150);
}

/** Cancels deferred refreshes when the host hides the WebView; rereads on show. */
function visibilityChanged(shown: boolean) {
  visible = shown;
  if (!shown) {
    clearTimeout(pending);
    listTurn++;
    detailTurn++;
  } else {
    scheduleRefresh();
  }
}

/**
 * Arranca: se suscribe a los avisos antes de leer, y abre el workflow del fragmento de la URL.
 * `onOpen` atiende el pedido de abrir uno desde el chat, para que la ventana decida qué hacer
 * con lo que tenga sin guardar.
 */
export async function init(onOpen: (id: string) => void = (id) => void open(id, true)): Promise<() => void> {
  const stops: Array<Promise<() => void>> = [];
  try {
    if (isTauri()) {
      visible = false;
      let receivedVisibility = false;
      stops.push(listen('workflow_changed', scheduleRefresh));
      stops.push(listen<{ id: string }>('workflows_open', (event) => onOpen(event.payload.id)));
      stops.push(listen<boolean>('workflows_visibility', ({ payload }) => {
        receivedVisibility = true;
        visibilityChanged(payload);
      }));
      await Promise.all(stops);
      const shown = await getCurrentWindow().isVisible();
      if (!receivedVisibility) visible = shown;
    }
    await Promise.all([loadCatalog(), refresh()]);
  } catch (error) {
    wf.loadError = textOf(error);
  }
  wf.ready = true;
  const target = decodeURIComponent(location.hash.replace(/^#/, ''));
  if (target) await open(target, true);
  return () => {
    visibilityChanged(false);
    for (const stop of stops) void stop.then((off) => off()).catch(() => {});
  };
}

/** Abre un workflow (reinicia la pila); con `proposal`, en el cambio que propuso el agente si hay uno. */
export async function open(id: string, proposal = false) {
  wf.stack = [id];
  wf.runId = null;
  wf.selection = [];
  clearCompare();
  deferredProposal = !visible && proposal ? id : undefined;
  if (!visible) return;
  await showDetail();
  if (proposal && currentId() === id) seeProposal();
}

/** Entra a un sub-workflow desde un nodo `flow.sub_workflow`. */
export async function enter(id: string) {
  if (!wf.list.some((item) => item.id === id)) return fail('not_found');
  wf.stack = [...wf.stack, id];
  wf.runId = null;
  wf.selection = [];
  clearCompare();
  await showDetail();
}

/** Vuelve un nivel, o a la lista si no hay más. */
export async function back() {
  wf.stack = wf.stack.slice(0, -1);
  wf.runId = null;
  wf.selection = [];
  clearCompare();
  await showDetail();
}

export async function pickRun(runId: string | null) {
  wf.runId = runId;
  await showDetail();
}

/** Ejecuta una acción de estado y relee; deja el error visible si falla. */
async function act(action: () => Promise<unknown>) {
  wf.busy = true;
  wf.error = null;
  try {
    await action();
  } catch (error) {
    fail(error);
  } finally {
    wf.busy = false;
  }
  await refresh();
}

/**
 * Aprueba una versión. Si le faltan permisos «siempre» de herramientas MCP, no
 * aprueba: deja la lista en `wf.grants` para que la persona confirme y se llame
 * otra vez con `grant`.
 */
export const approve = (id: string, version: number, grant = false) => act(async () => {
  wf.grants = null;
  try {
    await api.manage({ action: 'approve', id, version, grant_mcp: grant });
  } catch (error) {
    const message = String(error);
    if (!message.startsWith('needs_grants:')) throw error;
    wf.grants = { id, version, tools: message.slice('needs_grants:'.length).split('\n') };
  }
});
export const activate = (id: string) => act(() => api.manage({ action: 'activate', id }));
export const pause = (id: string) => act(() => api.manage({ action: 'pause', id }));
export const remove = (id: string) =>
  act(async () => {
    await api.manage({ action: 'delete', id });
    wf.stack = wf.stack.filter((item) => item !== id);
  });

/** Ejecuta ahora con las entradas dadas; la traza del run nuevo se elige sola. */
export async function runNow(id: string, inputs: unknown, dryRun = false) {
  await act(async () => {
    const started = await api.run({ workflow_id: id, inputs: inputs as never, dry_run: dryRun, pinned: {}, resume_from: null, until: null });
    if (currentId() === id) wf.runId = started.run_id;
  });
}

/** Retoma un run fallido desde el paso que falló: lo ya completado no se repite. El host
 * lo rechaza si el workflow cambió desde entonces. */
export async function retryRun(run: { id: string; workflow_id: string; dry_run: boolean }) {
  await act(async () => {
    const started = await api.run({ workflow_id: run.workflow_id, inputs: null as never, dry_run: run.dry_run, pinned: {}, resume_from: run.id, until: null });
    if (currentId() === run.workflow_id) wf.runId = started.run_id;
  });
}

export const cancelRun = (runId: string) => act(() => api.cancel(runId));

/** Cambia un tope global de disparos automáticos; un valor que no es un entero positivo se ignora. */
export function setLimit(key: 'runs_per_hour' | 'simultaneous', value: number) {
  const config = wf.config;
  if (!config || !Number.isInteger(value) || value < 1) return Promise.resolve();
  return act(() => api.setScheduler({ config: { ...config, [key]: value } }));
}

/** «Pausar todos los workflows»: el interruptor global del planificador. */
export function setAllPaused(paused: boolean) {
  const config = wf.config;
  if (!config) return Promise.resolve();
  return act(() => api.setScheduler({ config: { ...config, paused } }));
}

/** Valida una definición pegada (importar) sin guardarla. */
export async function validateDefinition(definition: unknown): Promise<Issue[]> {
  const view = await api.manage({ action: 'validate', definition: definition as never });
  return view.kind === 'issues' ? view.issues : [];
}

/** Guarda una definición importada como borrador y la abre. */
export async function importDefinition(definition: { id: string }) {
  await act(() => api.manage({ action: 'save', definition: definition as never, confirm_widening: false }));
  if (!wf.error) await open(definition.id);
}

/** Marca la comparación de la versión actual con `version` (diff visual); la define el host. */
export async function compare(version: number) {
  const id = currentId();
  if (!id) return;
  try {
    const view = await api.manage({ action: 'version', id, version });
    if (view.kind === 'version_definition' && currentId() === id) wf.cmp = { version, definition: view.definition };
  } catch (error) {
    fail(error);
  }
}

export function clearCompare() {
  wf.cmp = null;
  wf.proposal = false;
}

/** Muestra entero el cambio propuesto por el agente, marcado contra la versión actual. */
export function seeProposal() {
  if (!wf.detail?.proposed) return;
  const { definition, current_version: version } = wf.detail.record;
  wf.cmp = { version, definition };
  wf.proposal = true;
}

/** Restaura una versión vieja como versión nueva (vuelve a borrador y pide aprobación). */
export async function restore(version: number, confirm = false) {
  const id = currentId();
  if (!id) return;
  wf.error = null;
  try {
    const view = await api.manage({ action: 'version', id, version });
    if (view.kind !== 'version_definition') return;
    await api.manage({ action: 'save', definition: view.definition as never, confirm_widening: confirm });
    wf.widenRestore = null;
    wf.cmp = null;
  } catch (error) {
    // La versión vieja pide más que la aprobada: hace falta que la persona lo diga.
    if (String(error) === 'widens_permissions') wf.widenRestore = version;
    else fail(error);
  }
  await refresh();
}

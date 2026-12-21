/**
 * Del modelo de workflow al grafo del lienzo (TK #57). Sin dependencias de UI,
 * para poder probarlo con `node --test`.
 */
import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
import type { Risk } from '../shared/workflow-ipc/Risk';
import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
import type { Workflow } from '../shared/workflow-ipc/Workflow';
import type { EdgeWhen } from '../shared/workflow-ipc/EdgeWhen';

/** Orden de menor a mayor riesgo, igual que el de Rust. */
export const RISKS: Risk[] = ['read', 'notify', 'local_write', 'external', 'destructive'];

export const NODE_WIDTH = 248;
const ROW = 22;

/** `tipo@versión` → `tipo`. */
export function baseType(kind: string): string {
  const at = kind.indexOf('@');
  return at < 0 ? kind : kind.slice(0, at);
}

export type StepStatus = StepRecord['state'] | 'idle';

/** Lo que el lienzo dibuja en un nodo. */
export interface FlowNodeData extends Record<string, unknown> {
  nodeId: string;
  title: string;
  type: string;
  category: string;
  line: string;
  risk: Risk | null;
  sourcePorts: string[];
  isTrigger: boolean;
  /** Estado del último intento en el run elegido; `idle` si no pasó por aquí o no hay run. */
  status: StepStatus;
  /** Hay un run elegido (para distinguir «no pasó» de «sin traza»). */
  traced: boolean;
  /** Id del workflow al que entra un nodo `flow.sub_workflow`. */
  subWorkflow: string | null;
  note: string | null;
  /** Marca del diff visual contra otra versión. */
  diff: 'added' | 'changed' | 'removed' | null;
  /** Errores de validación que señalan a este nodo. */
  problems: string[];
  /** Salida fijada para ensayos. */
  pinned: boolean;
}

export interface FlowNode {
  id: string;
  type: 'step';
  position: { x: number; y: number };
  data: FlowNodeData;
  width: number;
  height: number;
}

export interface FlowEdge {
  id: string;
  source: string;
  target: string;
  sourceHandle: string;
  label: string;
  when: EdgeWhen;
  /** El camino recorrido por el run elegido. */
  walked: boolean;
}

export interface Flow {
  nodes: FlowNode[];
  edges: FlowEdge[];
}

/** Una línea con lo esencial de los parámetros, para el cuerpo del nodo. */
export function paramLine(params: unknown): string {
  if (params === null || typeof params !== 'object' || Array.isArray(params)) return '';
  const entries = Object.entries(params as Record<string, unknown>).filter(
    ([, value]) => value !== null && value !== undefined && value !== '',
  );
  if (entries.length === 0) return '';
  const [key, value] = entries[0];
  const text = typeof value === 'string' ? value : JSON.stringify(value);
  const line = `${key}: ${text.replace(/\s+/g, ' ')}`;
  return line.length > 56 ? `${line.slice(0, 55)}…` : line;
}

/** Puertos de salida de un nodo: los de su ficha (en `flow.switch`, sus casos y
 * `default`) más los que usan las aristas. */
export function sourcePorts(spec: ComponentSpec | undefined, used: string[], params?: unknown): string[] {
  const cases = spec?.type === 'flow.switch' ? (params as { cases?: { name?: unknown }[] } | null)?.cases : undefined;
  const ports = Array.isArray(cases)
    ? [...cases.map((item) => item?.name).filter((name): name is string => typeof name === 'string'), 'default']
    : [...(spec?.ports ?? [])];
  for (const port of used) if (!ports.includes(port)) ports.push(port);
  // Sin repetidos: dos casos con el mismo nombre son un solo puerto.
  return ports.length === 0 ? ['out'] : [...new Set(ports)];
}

/** Alto de un nodo: cabecera, línea de parámetros y una fila por puerto extra. */
export function nodeHeight(ports: number): number {
  return 76 + Math.max(0, ports - 1) * ROW;
}

/** Último intento de cada nodo del run (los reintentos pisan al anterior). */
export function lastSteps(steps: StepRecord[]): Map<string, StepRecord> {
  const result = new Map<string, StepRecord>();
  for (const step of [...steps].sort((a, b) => a.seq - b.seq)) {
    // Un paso de un bucle o sub-workflow lleva `/` en el camino: se muestra en el nodo que lo contiene.
    const owner = step.path.split('/')[0].replace(/\[\d+\]$/, '');
    if (owner === step.node_id || !step.path.includes('/')) result.set(step.node_id, step);
    else if (!result.has(owner)) result.set(owner, step);
  }
  return result;
}

/** Posición guardada por el editor en `ui.positions`, si la hay. */
export function savedPosition(def: Workflow, id: string): { x: number; y: number } | null {
  const ui = def.ui as { positions?: Record<string, { x?: unknown; y?: unknown }> } | null;
  const at = ui?.positions?.[id];
  return at && typeof at.x === 'number' && typeof at.y === 'number' ? { x: at.x, y: at.y } : null;
}

/**
 * Arma nodos y aristas. Los disparadores son nodos propios (`t:<id>`) que
 * apuntan a las raíces del grafo. Las posiciones quedan en 0 salvo las guardadas:
 * las completa `layout.ts`.
 */
export function buildFlow(
  def: Workflow,
  catalog: Map<string, ComponentSpec>,
  steps: StepRecord[] | null,
  extra: { marks?: Map<string, 'added' | 'changed' | 'removed'>; problems?: Map<string, string[]>; pinned?: Set<string> } = {},
): Flow {
  const stepOf = steps ? lastSteps(steps) : null;
  const usedPorts = new Map<string, string[]>();
  for (const edge of def.edges) {
    const list = usedPorts.get(edge.from) ?? [];
    const port = edge.port ?? 'out';
    if (!list.includes(port)) list.push(port);
    usedPorts.set(edge.from, list);
  }
  const nodes: FlowNode[] = [];
  const makeNode = (
    id: string,
    kind: string,
    params: unknown,
    isTrigger: boolean,
    note: string | null,
  ): FlowNode => {
    const spec = catalog.get(baseType(kind));
    const ports = sourcePorts(spec, usedPorts.get(id) ?? [], params);
    const step = stepOf?.get(id);
    const sub = baseType(kind) === 'flow.sub_workflow' ? subTarget(params) : null;
    const saved = savedPosition(def, id);
    return {
      id: isTrigger ? `t:${id}` : id,
      type: 'step',
      position: saved ?? { x: 0, y: 0 },
      width: NODE_WIDTH,
      height: nodeHeight(ports.length),
      data: {
        nodeId: id,
        title: spec?.title ?? kind,
        type: kind,
        category: spec?.category ?? 'flow',
        line: paramLine(params),
        risk: spec?.risk ?? null,
        sourcePorts: ports,
        isTrigger,
        status: step ? step.state : 'idle',
        traced: steps !== null && !isTrigger,
        subWorkflow: sub,
        note,
        diff: extra.marks?.get(isTrigger ? `t:${id}` : id) ?? null,
        problems: extra.problems?.get(isTrigger ? `t:${id}` : id) ?? [],
        pinned: extra.pinned?.has(id) ?? false,
      },
    };
  };
  for (const trigger of def.triggers) nodes.push(makeNode(trigger.id, trigger.type, trigger.params, true, null));
  for (const node of def.nodes) nodes.push(makeNode(node.id, node.type, node.params, false, node.note));

  const edges: FlowEdge[] = [];
  const reached = new Set<string>();
  def.edges.forEach((edge, index) => {
    const port = edge.port ?? 'out';
    const from = stepOf?.get(edge.from);
    const walked = !!from && stepOf!.has(edge.to) && (from.ports.length === 0 || from.ports.includes(port));
    reached.add(edge.to);
    edges.push({
      id: `e${index}:${edge.from}:${port}:${edge.to}`,
      source: edge.from,
      target: edge.to,
      sourceHandle: port,
      label: edgeLabel(port, edge.when),
      when: edge.when,
      walked,
    });
  });
  const roots = def.nodes.filter((node) => !reached.has(node.id));
  for (const trigger of def.triggers) {
    for (const root of roots) {
      edges.push({
        id: `t:${trigger.id}:${root.id}`,
        source: `t:${trigger.id}`,
        target: root.id,
        sourceHandle: 'out',
        label: '',
        when: 'success',
        walked: !!stepOf && stepOf.has(root.id),
      });
    }
  }
  return { nodes, edges };
}

function subTarget(params: unknown): string | null {
  const value = (params as { workflow?: unknown } | null)?.workflow;
  return typeof value === 'string' && value ? value : null;
}

/** Texto de una arista: el puerto (si no es el implícito) y `error`/`siempre`. */
export function edgeLabel(port: string, when: EdgeWhen): string {
  const parts: string[] = [];
  if (port !== 'out') parts.push(port);
  if (when === 'error') parts.push('✕ error');
  else if (when === 'always') parts.push('∞ siempre');
  return parts.join(' · ');
}

/** Cuenta cuántos pasos pasaron por cada estado, para el encabezado de la traza. */
export function countStates(steps: StepRecord[]): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const step of lastSteps(steps).values()) counts[step.state] = (counts[step.state] ?? 0) + 1;
  return counts;
}

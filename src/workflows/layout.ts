/**
 * Auto-layout del lienzo (TK #57): ELK en capas, de izquierda a derecha.
 * `layered` es el respaldo determinista, sin dependencias, y lo que prueban los
 * unitarios: nunca superpone dos nodos.
 */
import type { Flow, FlowNode } from './graph';

const GAP_X = 90;
const GAP_Y = 36;

/**
 * Capas por camino más largo desde las raíces; cada capa apila sus nodos
 * en vertical con un hueco. Los ciclos (que el validador impide) se cortan.
 */
export function layered(flow: Flow): Map<string, { x: number; y: number }> {
  const incoming = new Map<string, string[]>();
  for (const node of flow.nodes) incoming.set(node.id, []);
  for (const edge of flow.edges) incoming.get(edge.target)?.push(edge.source);
  const depth = new Map<string, number>();
  const visiting = new Set<string>();
  const depthOf = (id: string): number => {
    const known = depth.get(id);
    if (known !== undefined) return known;
    if (visiting.has(id)) return 0;
    visiting.add(id);
    const level = Math.max(-1, ...(incoming.get(id) ?? []).map(depthOf)) + 1;
    visiting.delete(id);
    depth.set(id, level);
    return level;
  };
  const columns = new Map<number, FlowNode[]>();
  for (const node of flow.nodes) {
    const level = depthOf(node.id);
    columns.set(level, [...(columns.get(level) ?? []), node]);
  }
  const positions = new Map<string, { x: number; y: number }>();
  let x = 0;
  for (const level of [...columns.keys()].sort((a, b) => a - b)) {
    const column = columns.get(level)!;
    let y = 0;
    for (const node of column) {
      positions.set(node.id, { x, y });
      y += node.height + GAP_Y;
    }
    x += Math.max(...column.map((node) => node.width)) + GAP_X;
  }
  return positions;
}

/** Dos rectángulos se superponen si comparten área (tocarse no cuenta). */
export function overlaps(
  a: { x: number; y: number; width: number; height: number },
  b: { x: number; y: number; width: number; height: number },
): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

/**
 * Posiciona los nodos que no traen posición guardada. ELK se carga solo al
 * pedirlo, para no sumar su peso al arranque de la ventana; si falla, rige `layered`.
 */
export async function autoLayout(flow: Flow, keep: Set<string>): Promise<Flow> {
  let positions = layered(flow);
  try {
    const { default: ELK } = await import('elkjs/lib/elk.bundled.js');
    const elk = new ELK();
    const graph = await elk.layout({
      id: 'root',
      layoutOptions: {
        'elk.algorithm': 'layered',
        'elk.direction': 'RIGHT',
        'elk.spacing.nodeNode': String(GAP_Y),
        'elk.layered.spacing.nodeNodeBetweenLayers': String(GAP_X),
      },
      children: flow.nodes.map((node) => ({ id: node.id, width: node.width, height: node.height })),
      edges: flow.edges.map((edge) => ({ id: edge.id, sources: [edge.source], targets: [edge.target] })),
    });
    const placed = new Map<string, { x: number; y: number }>();
    for (const child of graph.children ?? []) placed.set(child.id, { x: child.x ?? 0, y: child.y ?? 0 });
    if (placed.size === flow.nodes.length) positions = placed;
  } catch {
    // Se queda el respaldo.
  }
  return {
    ...flow,
    nodes: flow.nodes.map((node) => (keep.has(node.id) ? node : { ...node, position: positions.get(node.id) ?? node.position })),
  };
}

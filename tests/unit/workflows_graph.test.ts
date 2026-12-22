// Unitarios del lienzo de workflows (TK #57): `node --test tests/unit/`.
// Node 24 ejecuta TypeScript quitando los tipos; por eso los módulos probados solo importan tipos.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { buildFlow, edgeLabel, lastSteps, paramLine } from '../../src/workflows/graph.ts';
import { layered, overlaps } from '../../src/workflows/layout.ts';
import { cronWords, durationText } from '../../src/workflows/format.ts';

const node = (id, type = 'state.get', params = {}) => ({ id, type, params, timeout: null, retry: null, on_error: 'fail', note: null });
const edge = (from, to, port = null, when = 'success') => ({ from, to, port, when });
const def = (nodes, edges, triggers = [{ id: 't', type: 'trigger.manual', params: {} }]) => ({
  schema: 'boetos.workflow/v1', id: 'w', name: 'W', description: '', inputs: {}, outputs: {}, triggers,
  concurrency: { mode: 'queue', max: 1 }, nodes, edges,
  permissions: { fs: { read: [], write: [] }, net: [], mcp: [], llm: { max_tokens_per_run: 0 } }, ui: {},
});
const catalog = new Map([
  ['flow.if', { type: 'flow.if', title: 'Condición', category: 'flow', risk: 'read', ports: ['true', 'false'] }],
  ['state.get', { type: 'state.get', title: 'Leer', category: 'data', risk: 'read', ports: [] }],
  ['trigger.manual', { type: 'trigger.manual', title: 'A mano', category: 'trigger', risk: 'read', ports: [] }],
]);

function assertNoOverlap(flow) {
  const positions = layered(flow);
  const boxes = flow.nodes.map((n) => ({ id: n.id, ...positions.get(n.id), width: n.width, height: n.height }));
  for (let i = 0; i < boxes.length; i++)
    for (let j = i + 1; j < boxes.length; j++)
      assert.ok(!overlaps(boxes[i], boxes[j]), `${boxes[i].id} se superpone con ${boxes[j].id}`);
}

test('el layout en capas no superpone nodos (diamante y ramas paralelas)', () => {
  const diamond = def(
    ['a', 'b', 'c', 'd', 'e', 'f'].map((id) => node(id)),
    [edge('a', 'b'), edge('a', 'c'), edge('a', 'd'), edge('b', 'e'), edge('c', 'e'), edge('d', 'f'), edge('e', 'f')],
  );
  assertNoOverlap(buildFlow(diamond, catalog, null));
});

test('los nodos de una cadena quedan en columnas crecientes', () => {
  const flow = buildFlow(def([node('a'), node('b'), node('c')], [edge('a', 'b'), edge('b', 'c')]), catalog, null);
  const at = layered(flow);
  assert.ok(at.get('t:t').x < at.get('a').x && at.get('a').x < at.get('b').x && at.get('b').x < at.get('c').x);
});

test('un ciclo (que el validador impide) no cuelga el layout', () => {
  const flow = buildFlow(def([node('a'), node('b')], [edge('a', 'b'), edge('b', 'a')]), catalog, null);
  assertNoOverlap(flow);
});

test('los disparadores apuntan a las raíces y los puertos nombrados se conservan', () => {
  const flow = buildFlow(def([node('si', 'flow.if'), node('x'), node('y')], [edge('si', 'x', 'true'), edge('si', 'y', 'false', 'always')]), catalog, null);
  assert.deepEqual(flow.edges.filter((e) => e.source === 't:t').map((e) => e.target), ['si']);
  const si = flow.nodes.find((n) => n.id === 'si');
  assert.deepEqual(si.data.sourcePorts, ['true', 'false']);
  assert.ok(si.height > flow.nodes.find((n) => n.id === 'x').height, 'más puertos, más alto');
  assert.equal(edgeLabel('false', 'always'), 'false · ∞ siempre');
  assert.equal(edgeLabel('out', 'error'), '✕ error');
  assert.equal(edgeLabel('out', 'success'), '');
});

test('la traza marca el camino recorrido y distingue «no pasó» de «sin traza»', () => {
  const steps = [
    { seq: 1, node_id: 'a', path: 'a', state: 'completed', ports: ['out'] },
    { seq: 2, node_id: 'si', path: 'si', state: 'completed', ports: ['true'] },
    { seq: 3, node_id: 'x', path: 'x', state: 'failed', ports: [] },
  ];
  const d = def([node('a'), node('si', 'flow.if'), node('x'), node('y')], [edge('a', 'si'), edge('si', 'x', 'true'), edge('si', 'y', 'false')]);
  const traced = buildFlow(d, catalog, steps);
  assert.equal(traced.edges.find((e) => e.target === 'x').walked, true);
  assert.equal(traced.edges.find((e) => e.target === 'y').walked, false);
  assert.equal(traced.nodes.find((n) => n.id === 'y').data.status, 'idle');
  assert.equal(traced.nodes.find((n) => n.id === 'y').data.traced, true);
  assert.equal(traced.nodes.find((n) => n.id === 'x').data.status, 'failed');
  assert.equal(buildFlow(d, catalog, null).nodes.find((n) => n.id === 'y').data.traced, false);
});

test('el último intento de un nodo pisa al anterior y los pasos de un bucle se atribuyen al contenedor', () => {
  const steps = [
    { seq: 1, node_id: 'a', path: 'a', state: 'failed', ports: [] },
    { seq: 2, node_id: 'a', path: 'a', state: 'completed', ports: [] },
    { seq: 3, node_id: 'dentro', path: 'cada[2]/dentro', state: 'completed', ports: [] },
  ];
  const last = lastSteps(steps);
  assert.equal(last.get('a').state, 'completed');
  assert.equal(last.get('cada').node_id, 'dentro');
});

test('formato: parámetros, cron en palabras y duraciones', () => {
  assert.equal(paramLine({ key: 'k', y: 1 }), 'key: k');
  assert.equal(paramLine({}), '');
  assert.ok(paramLine({ texto: 'x'.repeat(200) }).endsWith('…'));
  assert.equal(cronWords('*/10 * * * *'), 'cada 10 min');
  assert.equal(cronWords('0 9 * * *'), 'todos los días a las 09:00');
  assert.equal(cronWords('30 8 * * 1-5', 'en'), 'on weekdays at 08:30');
  assert.equal(cronWords('1 2 3 4 5'), '1 2 3 4 5');
  assert.equal(durationText(850), '850 ms');
  assert.equal(durationText(4200), '4,2 s');
});

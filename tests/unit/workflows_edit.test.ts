// Unitarios de las operaciones del editor (TK #58): `npm run test:unit`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  addComponent, addNote, ancestors, connect, connectionProblem, copyItems, diffDefinitions, disconnect, extractToSub, reusableOutputs,
  fieldChanges, freeId, inputRows, inputsSchema, isEmptyDiff, issueTarget, notes, pasteItems, patchNode, positions,
  mergeForDiff, removeItems, resolvePath, setPath, setPosition, suggestions,
} from '../../src/workflows/edit.ts';

const node = (id, type = 'state.get', params = {}) => ({ id, type, params, timeout: null, retry: null, on_error: 'fail', note: null });
const def = (nodes = [], edges = [], extra = {}) => ({
  schema: 'boetos.workflow/v1', id: 'w', name: 'W', description: '', inputs: {}, outputs: {},
  triggers: [{ id: 't', type: 'trigger.manual', params: {} }], concurrency: { mode: 'single', max: 1 }, nodes, edges,
  permissions: { fs: { read: [], write: [] }, net: [], mcp: [], llm: { max_tokens_per_run: 0 } }, ui: {}, ...extra,
});
const spec = (type, category = 'io', extra = {}) => ({ type, version: 1, category, title: type, description: '', tags: [], params_schema: {}, outputs_schema: {}, ports: [], expression_params: [], examples: [{ title: 'x' }], risk: 'read', needs: [], core: true, ...extra });
const catalog = new Map([['flow.if', spec('flow.if', 'flow', { ports: ['true', 'false'] })], ['state.get', spec('state.get', 'data')]]);

test('agregar un componente le da un id libre, parámetros de ejemplo y posición', () => {
  let d = def();
  const first = addComponent(d, spec('notify.toast'), { x: 10, y: 20 });
  d = first.def;
  const second = addComponent(d, spec('notify.toast'));
  assert.equal(first.id, 'toast');
  assert.equal(second.id, 'toast_2');
  assert.deepEqual(second.def.nodes[0].params, { title: 'x' });
  assert.deepEqual(positions(second.def).toast, { x: 10, y: 20 });
  assert.equal(d.nodes.length, 1, 'no muta la definición de entrada');
});

test('un componente de la categoría trigger entra como disparador', () => {
  const { def: next, id } = addComponent(def(), spec('trigger.poll', 'trigger'), { x: 1, y: 2 });
  assert.equal(next.triggers.at(-1).id, id);
  assert.deepEqual(positions(next)[`t:${id}`], { x: 1, y: 2 });
});

test('una conexión inválida se rechaza con su motivo', () => {
  const d = def([node('a'), node('si', 'flow.if'), node('b')], [{ from: 'a', to: 'si', port: null, when: 'success' }]);
  assert.equal(connectionProblem(d, 'a', null, 'a', catalog), 'wf.conn.self');
  assert.equal(connectionProblem(d, 'si', 'true', 'a', catalog), 'wf.conn.cycle');
  assert.equal(connectionProblem(d, 'si', 'quizas', 'b', catalog), 'wf.conn.port');
  assert.equal(connectionProblem(d, 'a', null, 'si', catalog), 'wf.conn.duplicate');
  assert.equal(connectionProblem(d, 'a', null, 't:t', catalog), 'wf.conn.toTrigger');
  assert.equal(connectionProblem(d, 'a', null, 'nadie', catalog), 'wf.conn.unknown');
  assert.equal(connectionProblem(d, 'si', 'true', 'b', catalog), null);
  assert.equal(connectionProblem(d, 't:t', null, 'a', catalog), null);
});

test('conectar y desconectar usan el puerto y el cuándo', () => {
  let d = def([node('si', 'flow.if'), node('b'), node('c')]);
  d = connect(d, 'si', 'true', 'b');
  d = connect(d, 'si', 'false', 'c', 'error');
  assert.deepEqual(d.edges, [
    { from: 'si', to: 'b', port: 'true', when: 'success' },
    { from: 'si', to: 'c', port: 'false', when: 'error' },
  ]);
  assert.equal(disconnect(d, 'si', 'true', 'b').edges.length, 1);
  assert.equal(connect(d, 't:t', null, 'b'), d, 'las aristas de disparador no existen en el modelo');
});

test('borrar nodos quita sus aristas, posiciones y notas', () => {
  let d = def([node('a'), node('b')], [{ from: 'a', to: 'b', port: null, when: 'success' }]);
  d = setPosition(setPosition(d, 'a', 1, 1), 'b', 2, 2);
  d = addNote(d, 0, 0, 'hola').def;
  const next = removeItems(d, ['a', 'nota']);
  assert.deepEqual(next.nodes.map((n) => n.id), ['b']);
  assert.equal(next.edges.length, 0);
  assert.equal(positions(next).a, undefined);
  assert.equal(notes(next).length, 0);
});

test('copiar y pegar rehace los ids y solo las aristas internas', () => {
  const d = def([node('a'), node('b'), node('c')], [
    { from: 'a', to: 'b', port: null, when: 'success' }, { from: 'b', to: 'c', port: null, when: 'success' },
  ]);
  const pasted = pasteItems(d, copyItems(setPosition(d, 'a', 10, 10), ['a', 'b']));
  assert.deepEqual(pasted.ids, ['a_2', 'b_2']);
  assert.ok(pasted.def.edges.some((e) => e.from === 'a_2' && e.to === 'b_2'));
  assert.ok(!pasted.def.edges.some((e) => e.from === 'b_2' && e.to === 'c'), 'la arista que salía del grupo no se copia');
  assert.deepEqual(positions(pasted.def).a_2, { x: 50, y: 50 });
});

test('los parámetros se fijan por ruta sin tocar el resto', () => {
  const params = { detect: { strategy: 'changed' }, every: '10m' };
  assert.deepEqual(setPath(params, ['detect', 'key'], 'x'), { detect: { strategy: 'changed', key: 'x' }, every: '10m' });
  assert.deepEqual(setPath(params, ['detect', 'strategy'], undefined), { detect: {}, every: '10m' });
  assert.deepEqual(setPath(null, ['a', 'b'], 1), { a: { b: 1 } });
  assert.equal(patchNode(def([node('a')]), 'a', { on_error: 'continue' }).nodes[0].on_error, 'continue');
});

test('las entradas del workflow van y vienen entre filas y JSON Schema', () => {
  const schema = inputsSchema([
    { name: 'minimo', type: 'number', default: '5', description: 'mínimo', required: true },
    { name: 'activo', type: 'boolean', default: 'true', description: '', required: false },
    { name: 'mal nombre', type: 'string', default: '', description: '', required: false },
  ]);
  assert.deepEqual(schema, {
    type: 'object',
    properties: { minimo: { type: 'number', description: 'mínimo', default: 5 }, activo: { type: 'boolean', default: true } },
    required: ['minimo'],
  });
  assert.equal(inputsSchema([]).type, undefined);
  const rows = inputRows(def([], [], { inputs: schema }));
  assert.deepEqual(rows.map((r) => [r.name, r.type, r.default, r.required]), [['minimo', 'number', '5', true], ['activo', 'boolean', 'true', false]]);
});

test('un error de validación salta al nodo o disparador que señala', () => {
  const d = def([node('a'), node('b')]);
  assert.equal(issueTarget(d, '/nodes/1/params/cond'), 'b');
  assert.equal(issueTarget(d, '/triggers/0'), 't:t');
  assert.equal(issueTarget(d, '/name'), null);
});

test('el autocompletado ofrece solo lo que corre antes, las entradas y las variables', () => {
  const d = def(
    [node('a'), node('b', 'var.set', { name: 'total' }), node('c')],
    [{ from: 'a', to: 'b', port: null, when: 'success' }, { from: 'b', to: 'c', port: null, when: 'success' }],
    { inputs: inputsSchema([{ name: 'n', type: 'number', default: '', description: '', required: false }]) },
  );
  const list = suggestions(d, 'c');
  assert.ok(list.includes('nodes.a.output') && list.includes('nodes.b.output'));
  assert.ok(!list.includes('nodes.c.output'), 'un nodo no se ve a sí mismo');
  assert.ok(list.includes('inputs.n') && list.includes('vars.total') && list.includes('trigger.value'));
  assert.deepEqual(ancestors(d, 'c').sort(), ['a', 'b']);
});

test('la vista previa resuelve rutas sobre la traza', () => {
  const scope = { nodes: { a: { output: { n: 3 } } }, inputs: { x: 'hola' }, trigger: { kind: 'manual' } };
  assert.equal(resolvePath('nodes.a.output.n', scope), 3);
  assert.equal(resolvePath('inputs.x', scope), 'hola');
  assert.equal(resolvePath('nodes.zzz.output', scope), undefined);
  assert.equal(resolvePath('1 + 2', scope), undefined);
});

test('el diff marca nodos agregados, quitados y cambiados, parámetros y permisos; ignora la posición', () => {
  const before = def([node('a', 'state.get', { key: 'x' }), node('b')], [{ from: 'a', to: 'b', port: null, when: 'success' }]);
  const after = setPosition(def(
    [node('a', 'state.get', { key: 'y' }), node('c', 'notify.toast', { title: 't' })],
    [{ from: 'a', to: 'c', port: null, when: 'always' }],
    { permissions: { ...before.permissions, net: ['api.ejemplo.com'] }, name: 'Otro' },
  ), 'a', 5, 5);
  const diff = diffDefinitions(before, after);
  assert.deepEqual(diff.addedNodes, ['c']);
  assert.deepEqual(diff.removedNodes, ['b']);
  assert.deepEqual(diff.changedNodes[0].fields, [{ path: 'params.key', before: 'x', after: 'y' }]);
  assert.deepEqual(diff.addedEdges, ['a → c (always)']);
  assert.deepEqual(diff.removedEdges, ['a → b']);
  assert.ok(diff.permissions.some((p) => p.startsWith('net.0') && p.includes('api.ejemplo.com')), diff.permissions.join('|'));
  assert.deepEqual(diff.meta, ['nombre: «W» → «Otro»']);
  assert.equal(isEmptyDiff(diffDefinitions(before, setPosition(before, 'a', 9, 9))), true);
  assert.deepEqual(fieldChanges({ a: 1 }, { a: 1 }), []);
});

test('extraer a sub-workflow reemplaza el grupo por una llamada y respeta entradas y salidas únicas', () => {
  const d = def(
    ['a', 'b', 'c', 'd'].map((id) => node(id, 'notify.toast')),
    [
      { from: 'a', to: 'b', port: null, when: 'success' },
      { from: 'b', to: 'c', port: null, when: 'success' },
      { from: 'c', to: 'd', port: null, when: 'success' },
    ],
  );
  const result = extractToSub(d, ['b', 'c'], 'grupo', 'Grupo');
  assert.ok(!('error' in result));
  assert.deepEqual(result.sub.nodes.map((n) => n.id), ['b', 'c']);
  assert.deepEqual(result.sub.edges, [{ from: 'b', to: 'c', port: null, when: 'success' }]);
  assert.deepEqual(result.parent.nodes.map((n) => n.id), ['a', 'd', 'llamar']);
  assert.deepEqual(result.parent.edges.map((e) => `${e.from}>${e.to}`), ['a>llamar', 'llamar>d']);
  assert.deepEqual(result.parent.nodes.at(-1).params, { workflow: 'grupo' });
  assert.equal(extractToSub(d, ['b'], 'x', 'X').error, 'wf.extract.few');
  const forked = def(['a', 'b', 'c'].map((id) => node(id, 'notify.toast')), [{ from: 'a', to: 'b', port: null, when: 'success' }, { from: 'a', to: 'c', port: null, when: 'success' }]);
  assert.equal(extractToSub(forked, ['b', 'c'], 'x', 'X').error, 'wf.extract.entries');
  assert.equal(freeId(d, 'nodo con espacios'), 'nodo_con_espacios');
});

test('el diff visual junta lo nuevo y lo quitado en un solo grafo con marcas', () => {
  const before = def([node('a'), node('b')], [{ from: 'a', to: 'b', port: null, when: 'success' }]);
  const after = def([node('a', 'state.get', { key: 'z' }), node('c')], [{ from: 'a', to: 'c', port: null, when: 'success' }]);
  const { merged, marks } = mergeForDiff(before, after);
  assert.deepEqual(merged.nodes.map((n) => n.id).sort(), ['a', 'b', 'c']);
  assert.equal(marks.get('a'), 'changed');
  assert.equal(marks.get('b'), 'removed');
  assert.equal(marks.get('c'), 'added');
  assert.equal(merged.edges.length, 2, 'la arista quitada también se dibuja');
});
test('extraer pasa como entradas lo que cruza el borde y rechaza lo que no puede', () => {
  const node = (id: string, params: unknown) => ({ id, type: 'x', params, timeout: null, retry: null, on_error: 'fail', note: null });
  const edge = (from: string, to: string) => ({ from, to, port: null, when: 'success' });
  const def = {
    id: 'w', name: 'w', triggers: [], ui: {}, inputs: {}, outputs: {},
    nodes: [
      node('a', {}),
      node('b', { text: '{{ nodes.a.output.n }} {{ inputs.q }} nodes.a.output' }),
      node('c', { text: '{{ nodes.b.output }}' }),
      node('d', { text: '{{ nodes.c.output.x }}' }),
    ],
    edges: [edge('a', 'b'), edge('b', 'c'), edge('c', 'd')],
  } as never;
  const result = extractToSub(def, ['b', 'c'], 'g', 'G');
  assert.ok('sub' in result);
  assert.equal((result.sub.nodes[0].params as { text: string }).text, '{{ inputs.a_output.n }} {{ inputs.q }} nodes.a.output');
  assert.deepEqual((result.parent.nodes.find((n) => n.id === result.call)!.params as { inputs: unknown }).inputs, {
    a_output: '{{ nodes.a.output }}', q: '{{ inputs.q }}',
  });
  assert.equal((result.parent.nodes.find((n) => n.id === 'd')!.params as { text: string }).text, `{{ nodes.${result.call}.output.x }}`);
  const middle = structuredClone(def) as { nodes: { params: unknown }[] };
  middle.nodes[3].params = { text: '{{ nodes.b.output }}' };
  assert.deepEqual(extractToSub(middle as never, ['b', 'c'], 'g', 'G'), { error: 'wf.extract.refs' });
});

test('reejecutar desde un paso solo reutiliza lo que no cambió', () => {
  const node = (id: string, value: number) => ({ id, type: 'x', params: { value }, timeout: null, retry: null, on_error: 'fail', note: null });
  const edge = (from: string, to: string) => ({ from, to, port: null, when: 'success' });
  const ran = { nodes: [node('a', 1), node('b', 1), node('c', 1)], edges: [edge('a', 'b'), edge('b', 'c')] } as never;
  const step = (id: string, output: unknown) => ({ node_id: id, path: id, state: 'completed', output });
  const steps = [step('a', 1), step('b', 2)];
  assert.deepEqual(reusableOutputs(ran, ran, steps, 'c'), { a: 1, b: 2 });
  const changed = { nodes: [node('a', 9), node('b', 1), node('c', 1)], edges: (ran as { edges: unknown[] }).edges } as never;
  assert.deepEqual(reusableOutputs(changed, ran, steps, 'c'), {});
  assert.deepEqual(reusableOutputs(ran, ran, [step('a', { _truncated: true }), step('b', 2)], 'c'), { b: 2 });
});

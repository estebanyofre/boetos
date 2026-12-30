// Estado de la ventana de workflows y de su editor (TK #96): errores que quedan y respuestas tardías.
import assert from 'node:assert/strict';
import { beforeEach, test } from 'node:test';

type Args = { request?: { action: string; id?: string }; workflowId?: string };
/** Respuesta del host por acción; cada prueba cambia las suyas. */
let replies: Record<string, (args: Args) => unknown> = {};
(globalThis as Record<string, unknown>).window = {
  __TAURI_INTERNALS__: {
    invoke: async (command: string, args: Args) => {
      const action = args.request?.action;
      const reply = (action && replies[action]) || replies[command];
      if (reply) return reply(args);
      throw `sin respuesta de prueba: ${command} ${action ?? ''}`;
    },
  },
};

const { activate, open, refresh, wf } = await import('../../src/workflows/store.svelte.ts');
const { ed, flushJson, insert, move, mutate, pending, removeSelection, save, saveAndClose, startEdit, stopEdit, undo } = await import('../../src/workflows/editor.svelte.ts');

const definition = (id: string) => ({ schema: 'boetos.workflow/v1', id, name: id, nodes: [], edges: [], triggers: [], ui: {} });
const detail = (id: string) => ({ kind: 'detail', record: { id, definition: definition(id) }, issues: [], summary: {}, versions: [] });
const gate = () => {
  let release = () => {};
  const wait = new Promise<void>((resolve) => { release = resolve; });
  return { wait, release: () => release() };
};

beforeEach(() => {
  stopEdit();
  Object.assign(wf, { stack: [], detail: null, error: null, loadError: null });
  replies = {
    list: () => ({ kind: 'list', workflows: [{ id: 'a' }, { id: 'b' }], triggers: {} }),
    workflow_scheduler: () => ({ config: null, triggers: [] }),
    workflow_runs: () => ({ kind: 'list', runs: [] }),
    describe: ({ request }) => detail(request!.id!),
    validate: () => ({ kind: 'issues', issues: [] }),
    save: () => ({ kind: 'saved' }),
  };
});

test('el error de una acción sobrevive a la relectura y se va con la siguiente', async () => {
  replies.activate = () => { throw 'no se puede activar'; };
  await open('a');
  await activate('a');
  await refresh();
  assert.equal(wf.error, 'no se puede activar');
  replies.activate = () => null;
  await activate('a');
  assert.equal(wf.error, null);
});

test('un error al leer se va cuando una lectura sale bien', async () => {
  const list = replies.list;
  replies.list = () => { throw 'storage'; };
  await refresh();
  assert.equal(wf.loadError, 'storage');
  replies.list = list;
  await refresh();
  assert.equal(wf.loadError, null);
});

test('una respuesta tardía no pisa el workflow abierto después', async () => {
  const { wait, release } = gate();
  replies.describe = async ({ request }) => {
    if (request!.id === 'a') await wait;
    return detail(request!.id!);
  };
  const slow = open('a');
  await open('b');
  release();
  await slow;
  assert.equal(wf.detail?.record.id, 'b');
});

test('lo editado durante un guardado sigue pendiente y no se pierde al cerrar', async () => {
  await startEdit(definition('a') as never, 'a');
  mutate((def) => ({ ...def, name: 'uno' }));
  const { wait, release } = gate();
  replies.save = async () => { await wait; return { kind: 'saved' }; };
  const closing = saveAndClose();
  mutate((def) => ({ ...def, name: 'dos' }));
  assert.equal(await save(), false, 'no se guarda dos veces a la vez');
  release();
  await closing;
  assert.deepEqual([ed.on, ed.dirty, ed.def?.name], [true, true, 'dos']);
  await saveAndClose();
  assert.equal(ed.on, false);
});

const node = (id: string) => ({ id, type: 'data.set', params: {} });
const editing = async (ids: string[]) => startEdit({
  ...definition('a'), nodes: ids.map(node),
  ui: { positions: Object.fromEntries(ids.map((id, i) => [id, { x: i * 100, y: 0 }])) },
} as never, 'a');

test('hay una sola selección: se borra lo que se ve elegido, también tras insertar', async () => {
  await editing(['x']);
  wf.selection = ['x'];
  insert({ type: 'data.set', category: 'data', title: 'Fijar', params_schema: {} } as never, { x: 0, y: 0 });
  const added = wf.selection[0];
  assert.notEqual(added, 'x');
  wf.selection = ['x'];
  removeSelection();
  assert.deepEqual(ed.def!.nodes.map((n) => n.id), [added]);
  assert.deepEqual(wf.selection, []);
});

test('el JSON sin aplicar cuenta como pendiente, se aplica al guardar y si no se lee se explica', async () => {
  await editing(['x']);
  assert.equal(pending(), false);
  ed.json = '{ roto';
  assert.equal(pending(), true);
  assert.equal(await save(), false);
  assert.ok(ed.jsonError);
  assert.equal(wf.view, 'json');
  mutate((def) => ({ ...def, name: 'otro' }));
  assert.equal(ed.def!.name, 'a');
  ed.json = JSON.stringify({ ...ed.def, name: 'desde json' });
  assert.equal(await save(), true);
  assert.equal(ed.def!.name, 'desde json');
  assert.equal(pending(), false);
  assert.equal(flushJson(), true);
});

test('mover varios se deshace en un paso y no moverse no agrega historial', async () => {
  await editing(['x', 'y']);
  move([{ id: 'x', x: 0, y: 0 }, { id: 'y', x: 100, y: 0 }]);
  assert.equal(ed.past.length, 0);
  move([{ id: 'x', x: 5, y: 5 }, { id: 'y', x: 105, y: 5 }]);
  assert.equal(ed.past.length, 1);
  undo();
  assert.deepEqual((ed.def!.ui as { positions: unknown }).positions, { x: { x: 0, y: 0 }, y: { x: 100, y: 0 } });
});

test('guardar un borrador nuevo lo deja abierto para ver sus ensayos', async () => {
  wf.stack = ['b'];
  await startEdit(definition('nuevo') as never, null);
  assert.equal(await save(), true);
  assert.deepEqual(wf.stack, ['nuevo']);
});

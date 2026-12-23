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
const { ed, mutate, save, saveAndClose, startEdit, stopEdit } = await import('../../src/workflows/editor.svelte.ts');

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

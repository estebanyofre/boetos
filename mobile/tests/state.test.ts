import assert from 'node:assert/strict';
import { test } from 'node:test';
import { dictated, grouped, phoneDecidable, speakable, titleOf, done, failed, reminderChanges, LOCK_AFTER_MS, mustLock, open, progress, start, visibleDraft, type Chat } from '../src/state.ts';

const message = (id: string, ordinal: number, role = 'user', chat = 'c1'): Message =>
  ({ id, ordinal, role, chat, content: id });

test('un chat nuevo toma el id de la PC y la respuesta reemplaza al borrador', () => {
  let state = start(open(null));
  state = progress(state, { kind: 'accepted', message: message('u', 1) });
  state = progress(state, { kind: 'text', text: 'bue' });
  state = progress(state, { kind: 'text', text: 'nas' });
  assert.equal(state.chat, 'c1');
  assert.equal(state.draft, 'buenas');
  state = done(state, message('a', 2, 'assistant'));
  assert.deepEqual(state.messages.map((item) => item.id), ['u', 'a']);
  assert.equal(state.draft, '');
  assert.equal(state.sending, false);
});

test('un mensaje repetido no se duplica y queda en orden', () => {
  let state = open('c1', [message('b', 2)]);
  state = progress(state, { kind: 'accepted', message: message('a', 1) });
  state = progress(state, { kind: 'accepted', message: message('a', 1) });
  assert.deepEqual(state.messages.map((item) => item.id), ['a', 'b']);
});

test('un fallo descarta lo parcial y conserva lo guardado', () => {
  let state = progress(start(open('c1', [message('u', 1)])), { kind: 'text', text: 'a medias' });
  state = failed(state);
  assert.equal(state.draft, '');
  assert.equal(state.sending, false);
  assert.equal(state.messages.length, 1);
});

test('se bloquea solo tras un rato en segundo plano', () => {
  assert.equal(mustLock(null, 10), false);
  assert.equal(mustLock(0, LOCK_AFTER_MS), false);
  assert.equal(mustLock(0, LOCK_AFTER_MS + 1), true);
});

test('un bloque del agente a medio llegar no se muestra', () => {
  assert.equal(visibleDraft('Hola\n```boetos-questions\n{"id":'), 'Hola');
  const closed = 'Hola\n```boetos-questions\n{}\n```';
  assert.equal(visibleDraft(closed), closed);
  assert.equal(visibleDraft('```js\nx'), '```js\nx');
});

test('lo que se lee en voz alta no lleva herramientas, código ni signos', () => {
  const reply = '## Estado\n> ⚙ Leí el repo\n**Todo** bien, ver [el informe](https://x.test/a).\n\n```sh\nrm x\n```\n- uno\n| a | b |\n|---|---|';
  const spoken = speakable(reply);
  for (const gone of ['⚙', 'rm x', '#', '*', 'https', '---']) assert.ok(!spoken.includes(gone), gone);
  assert.ok(spoken.includes('Todo bien, ver el informe'));
  assert.ok(spoken.includes('uno'));
});

test('el dictado se suma a lo escrito', () => {
  assert.equal(dictated('', ' hola '), 'hola');
  assert.equal(dictated('che', 'hola'), 'che hola');
  assert.equal(dictated('che', ''), 'che');
});

test('la lista junta cada proyecto con sus chats y deja al final los que no tienen', () => {
  const chat = (id: string, project = ''): Chat => ({ id, title: id, approval: 'semi_automatic', project });
  const groups = grouped({
    chats: [chat('a', 'p1'), chat('b'), chat('c', 'p2'), chat('d', 'p1')],
    projects: [{ id: 'p1', name: 'Uno' }, { id: 'p2', name: 'Dos' }],
    default_approval: 'semi_automatic',
  });
  assert.deepEqual(groups.map((group) => [group.id, group.chats.map((item) => item.id)]), [['p1', ['a', 'd']], ['p2', ['c']], ['', ['b']]]);
});

test('desde el teléfono se deciden las tarjetas de acciones y herramientas, sin claves ni siempre', () => {
  const card = (kind: string, secrets: string[], buttons: string[]) =>
    ({ id: 'x', kind, title: 't', rows: [], warning: '', secrets, assign: null, buttons }) as never;
  assert.ok(phoneDecidable(card('action', [], ['once', 'reject'])));
  assert.ok(phoneDecidable(card('mcp_call', [], ['once', 'always', 'reject'])));
  assert.ok(!phoneDecidable(card('setting', [], ['once', 'reject'])));
  assert.ok(!phoneDecidable(card('mcp_add', ['TOKEN'], ['apply', 'reject'])));
  assert.ok(!phoneDecidable(card('action', [], ['apply'])));
});

test('el título de un chat nuevo sale de la primera línea del mensaje', () => {
  assert.equal(titleOf('  Hola, ¿cómo estás?\nY más texto  '), 'Hola, ¿cómo estás?');
  assert.equal(titleOf('x'.repeat(80)).length, 60);
});

test('las alarmas siguen a los recordatorios de la PC', () => {
  const at = (id: number, seconds: number) => ({ id, text: 'x', at: seconds });
  const now = 1_000_000;
  const { stale, upcoming } = reminderChanges(
    [at(1, 5_000), at(2, 5_000), at(3, 1_030), at(4, 500)],
    [at(1, 5_000), at(5, 2_000), at(6, 999)],
    now,
  );
  // La 3 está por sonar y la 4 ya sonó: no se tocan.
  assert.deepEqual(stale, [2]);
  assert.deepEqual(upcoming.map((item) => item.id), [1, 5]);
});

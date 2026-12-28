import assert from 'node:assert/strict';
import { test } from 'node:test';
import { done, failed, LOCK_AFTER_MS, mustLock, open, progress, start, visibleDraft, type Message } from '../src/state.ts';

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

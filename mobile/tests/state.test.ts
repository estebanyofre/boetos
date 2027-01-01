import assert from 'node:assert/strict';
import { test } from 'node:test';
import { backgroundLock, canRead, dictated, grouped, phoneDecidable, speakable, titleOf, applyMessagePage, mergeChatPage, done, failed, reminderChanges, LOCK_AFTER_MS, open, parkDrafts, progress, start, visibleDraft, selectRoom, sendMessage, type Chat, type Message, type ChatSession, type Progress } from '../src/state.ts';
import { addPlaceReminder, MIN_RADIUS, noPlaces, removePlace, savePlace } from '../src/places.ts';

const message = (id: string, ordinal: number, role = 'user', chat = 'c1'): Message =>
  ({ id, ordinal, role, chat, content: id, status: 'complete', error_code: null });

const chat = (id: string): Chat => ({ id, title: id, approval: 'semi_automatic', project: '' });

test('volver mientras se crea el chat no interrumpe ni duplica el envío', async () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const room = selectRoom(session, null, 'manual', 'p');
  room.text = 'hola';
  const creation = Promise.withResolvers<Chat>();
  const calls: string[][] = [];
  const transport = {
    create: () => creation.promise,
    send: async (id: string, text: string) => {
      calls.push([id, text]);
      return message('respuesta', 2, 'assistant');
    },
  };
  const sending = sendMessage(session, room, transport);
  assert.equal(await sendMessage(session, room, transport), undefined);
  selectRoom(session, chat('otro'), 'manual');
  creation.resolve(chat('c1'));
  await sending;
  assert.deepEqual(calls, [['c1', 'hola']]);
  assert.equal(session.selected?.conversation.chat, 'otro');
  assert.equal(selectRoom(session, chat('c1'), 'manual'), room);
  assert.equal(room.text, '');
});

test('las fotos viajan con el envío y se descartan cuando la PC lo confirma', async () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const room = selectRoom(session, null, 'manual');
  room.images = ['data:image/png;base64,QUJD'];
  const titles: string[] = [];
  const sent: string[][] = [];
  await sendMessage(session, room, {
    untitled: 'Imagen',
    create: async ({ title }) => { titles.push(title); return chat('c1'); },
    send: async (_chat, text, _requestId, _update, images) => {
      sent.push([text, ...images]);
      return message('respuesta', 2, 'assistant');
    },
  });
  assert.deepEqual(titles, ['Imagen']);
  assert.deepEqual(sent, [['', 'QUJD']]);
  assert.deepEqual(room.images, []);
});

test('un corte conserva el texto exacto de su chat y reintenta con el mismo id', async () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const room = selectRoom(session, chat('c1'), 'manual');
  room.text = '  hola\n';
  const pending = Promise.withResolvers<Message>();
  const requestIds: string[] = [];
  const sending = sendMessage(session, room, {
    create: async () => assert.fail('el chat ya existe'),
    send: (_chat, text, requestId) => {
      assert.equal(text, 'hola');
      requestIds.push(requestId);
      return pending.promise;
    },
  });
  const other = selectRoom(session, chat('c2'), 'manual');
  other.text = 'otro borrador';
  pending.reject('unreachable');
  await assert.rejects(sending, (error) => error === 'unreachable');
  assert.equal(other.text, 'otro borrador');
  assert.equal(room.text, '  hola\n');
  assert.equal(room.sendError, 'unreachable');
  await sendMessage(session, room, {
    create: async () => assert.fail('el chat ya existe'),
    send: async (_chat, _text, requestId, update) => {
      requestIds.push(requestId);
      update({ kind: 'accepted', message: message('hola', 1) });
      room.text = 'siguiente';
      return message('respuesta', 2, 'assistant');
    },
  });
  assert.equal(requestIds[0], requestIds[1]);
  assert.equal(room.text, 'siguiente');
  assert.equal(room.sendError, null);
});

test('los borradores y su configuración se conservan entre chats y al bloquear', () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const room = selectRoom(session, chat('c1'), 'manual');
  room.text = 'borrador uno';
  const newRoom = selectRoom(session, null, 'manual', 'p');
  newRoom.text = 'chat por crear';
  newRoom.config.approval = 'automatic';
  assert.equal(selectRoom(session, chat('c1'), 'manual').text, 'borrador uno');
  assert.equal(selectRoom(session, null, 'semi_automatic', 'p').config.approval, 'automatic');
  assert.equal(session.selected?.text, 'chat por crear');
  assert.notEqual(selectRoom(session, null, 'manual').text, newRoom.text);
});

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

test('un corte del enlace descarta el borrador local y conserva lo guardado', () => {
  let state = progress(start(open('c1', [message('u', 1)])), { kind: 'text', text: 'a medias' });
  state = failed(state);
  assert.equal(state.draft, '');
  assert.equal(state.sending, false);
  assert.equal(state.messages.length, 1);
});

test('el parcial guardado por la PC conserva su estado y el teléfono no lo lee', () => {
  const state = progress(start(open('c1', [message('u', 1)])), { kind: 'text', text: 'a medias' });
  for (const status of ['stopped', 'failed'] as const) {
    const reply = { ...message('a medias', 2, 'assistant'), status };
    const result = done(state, reply);
    assert.deepEqual(result.messages.at(-1), reply);
    assert.equal(result.draft, '');
    assert.equal(canRead(reply), false);
  }
  assert.equal(canRead({ ...message('terminado', 2, 'assistant'), status: 'complete' }), true);
});

test('la sesión vence al minuto sin esperar a que vuelva a primer plano', (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: 0 });
  const expired = t.mock.fn();
  const lock = backgroundLock(expired);
  lock.hide();
  t.mock.timers.tick(LOCK_AFTER_MS - 1);
  lock.hide();
  assert.equal(expired.mock.callCount(), 0);
  t.mock.timers.tick(1);
  assert.equal(expired.mock.callCount(), 1);
  lock.show();
  assert.equal(expired.mock.callCount(), 1);
});

test('al volver temprano se cancela el plazo; si se suspendió el temporizador se comprueba al volver', (t) => {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: 0 });
  const expired = t.mock.fn();
  const lock = backgroundLock(expired);
  lock.hide();
  t.mock.timers.tick(LOCK_AFTER_MS - 1);
  lock.show();
  t.mock.timers.tick(1);
  assert.equal(expired.mock.callCount(), 0);

  lock.hide();
  t.mock.timers.setTime(2 * LOCK_AFTER_MS);
  assert.equal(expired.mock.callCount(), 0);
  lock.show();
  assert.equal(expired.mock.callCount(), 1);
  t.mock.timers.tick(1);
  assert.equal(expired.mock.callCount(), 1);
});

test('al bloquear solo quedan los borradores, el chat elegido y los ids pendientes', async () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const previous = selectRoom(session, chat('c2'), 'manual');
  previous.text = 'otro borrador';
  const active = selectRoom(session, chat('c1'), 'manual');
  active.conversation = open('c1', [message('historial', 1)]);
  active.text = 'texto por confirmar';
  const pending = Promise.withResolvers<Message>();
  let update!: (event: Progress) => void;
  let expectedId = '';
  const sending = sendMessage(session, active, {
    create: async () => assert.fail('el chat ya existe'),
    send: (_chat, _text, requestId, progress) => {
      expectedId = requestId;
      update = progress;
      return pending.promise;
    },
  });
  update({ kind: 'text', text: 'respuesta parcial' });

  const parked = parkDrafts(session);
  assert.equal(parked.selectedKey, 'chat:c1');
  const restored = { rooms: parked.rooms, selected: parked.rooms['chat:c1']! };
  assert.equal(restored.selected.text, 'texto por confirmar');
  assert.equal(parked.rooms['chat:c2']?.text, 'otro borrador');
  assert.deepEqual(restored.selected.conversation, open('c1'));
  assert.equal(active.text, '');
  assert.deepEqual(active.conversation, open('c1'));

  update({ kind: 'accepted', message: message('tarde', 2) });
  pending.resolve(message('respuesta tardía', 3, 'assistant'));
  await sending;
  assert.deepEqual(active.conversation, open('c1'));
  await sendMessage(restored, restored.selected, {
    create: async () => assert.fail('el chat ya existe'),
    send: async (_chat, _text, requestId) => {
      assert.equal(requestId, expectedId);
      return message('respuesta', 3, 'assistant');
    },
  });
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

test('la lista junta cada proyecto con sus chats y pone primero el grupo con actividad más reciente', () => {
  const chat = (id: string, project = ''): Chat => ({ id, title: id, approval: 'semi_automatic', project });
  const groups = grouped({
    chats: [chat('a', 'p1'), chat('b'), chat('c', 'p2'), chat('d', 'p1')],
    projects: [{ id: 'p1', name: 'Uno' }, { id: 'p2', name: 'Dos' }],
    default_approval: 'semi_automatic',
  });
  assert.deepEqual(groups.map((group) => [group.id, group.chats.map((item) => item.id)]), [['p1', ['a', 'd']], ['', ['b']], ['p2', ['c']]]);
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
  assert.equal(titleOf(`${'x'.repeat(59)}😀!`), `${'x'.repeat(59)}😀`);
});

test('las alarmas siguen a los recordatorios de la PC', () => {
  const at = (id: number, seconds: number) => ({ id, text: 'x', at: seconds });
  const now = 1_000_000;
  const { stale, upcoming } = reminderChanges(
    [at(1, 5_000), at(2, 5_000), at(3, 1_030), at(4, 500)],
    [at(1, 5_000), at(5, 2_000), at(6, 999), { ...at(7, 3_000), lost: true }],
    now,
  );
  // La 3 está por sonar y la 4 ya sonó: no se tocan. La 7, perdida en la PC, no se programa.
  assert.deepEqual(stale, [2]);
  assert.deepEqual(upcoming.map((item) => item.id), [1, 5]);
});

test('las páginas se unen sin duplicar ni perder lo ya cargado', () => {
  const room = selectRoom({ rooms: {}, selected: null }, chat('c1'), 'manual');
  applyMessagePage(room, { messages: [message('c', 3)], more: true, responding: true }, 'latest');
  applyMessagePage(room, { messages: [message('a', 1), message('b', 2)], more: false, responding: true }, 'earlier');
  applyMessagePage(room, { messages: [message('c', 3), message('d', 4)], more: false, responding: false }, 'newer');
  assert.deepEqual(room.conversation.messages.map((m) => m.id), ['a', 'b', 'c', 'd']);
  assert.equal(room.earlier, false);
  assert.equal(room.responding, false);
  assert.deepEqual(mergeChatPage([chat('a'), chat('b')], [chat('b'), chat('c')], true).map((c) => c.id), ['b', 'c', 'a']);
  assert.deepEqual(mergeChatPage([chat('a'), chat('b')], [chat('b'), chat('c')], false).map((c) => c.id), ['a', 'b', 'c']);
});

test('mientras la PC responde no se envía y el borrador queda', async () => {
  const session: ChatSession = { rooms: {}, selected: null };
  const room = selectRoom(session, chat('c1'), 'manual');
  room.text = 'otra cosa';
  room.responding = true;
  const never = () => assert.fail('no debía enviar');
  assert.equal(await sendMessage(session, room, { create: never, send: never }), undefined);
  assert.equal(room.text, 'otra cosa');
});

test('lugares: radio mínimo, sin posición no se guarda y borrar el lugar borra sus avisos', () => {
  assert.deepEqual(savePlace(noPlaces, { name: 'Casa', radius: 10 }), noPlaces, 'permiso negado: sin posición no hay lugar');
  let state = savePlace(noPlaces, { name: ' Casa ', radius: 10, at: { lat: 1, lon: 2 } });
  assert.equal(state.places[0]!.name, 'Casa');
  assert.equal(state.places[0]!.radius, MIN_RADIUS);
  state = addPlaceReminder(state, state.places[0]!.id, 'pan', 'arrive');
  assert.equal(state.reminders.length, 1);
  assert.equal(addPlaceReminder(state, 99, 'pan', 'leave'), state);
  state = savePlace(state, { id: state.places[0]!.id, name: 'Hogar', radius: 300 });
  assert.deepEqual([state.places[0]!.name, state.places[0]!.radius, state.places[0]!.lat], ['Hogar', 300, 1]);
  assert.deepEqual(removePlace(state, state.places[0]!.id), noPlaces);
});

test('un recordatorio ya avisado no cuenta como pendiente', () => {
  let state = savePlace(noPlaces, { name: 'Casa', radius: 200, at: { lat: 1, lon: 2 } });
  for (let i = 0; i < 50; i++) state = addPlaceReminder(state, 1, `n${i}`, 'arrive');
  assert.equal(addPlaceReminder(state, 1, 'otro', 'arrive'), state, 'tope de pendientes');
  state = { ...state, reminders: state.reminders.map((item) => (item.id === 1 ? { ...item, fired: true } : item)) };
  assert.equal(addPlaceReminder(state, 1, 'otro', 'arrive').reminders.length, 51);
});

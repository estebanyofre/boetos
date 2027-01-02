// Estado del chat del panel (TK #96): cada respuesta, borrador y error es de su conversación.
import { blocksAsText, resolutionOf, splitBlocks } from '../../src/shared/questions.ts';
import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { ConversationApi } from '../../src/panel/conversation-api.ts';
import { ConversationSync, PAGE, STEP } from '../../src/panel/conversations.svelte.ts';
import type { Conversation, Message } from '../../src/shared/ipc.generated.ts';
import { conversationMessageMarkdown } from '../../src/panel/conversation-markdown.ts';

test('las citas web usan solo bloques de fuentes válidos y se copian sin leerlas en voz alta', () => {
  const url = 'https://fake.invalid/leida';
  const fence = '```boetos-sources\n' + JSON.stringify([url]) + '\n```';
  const content = 'Listo.\n\n' + fence;
  assert.deepEqual(splitBlocks(fence), [{ kind: 'sources', urls: [url] }]);
  assert.equal(blocksAsText(content).trim(), 'Listo.');
  assert.match(conversationMessageMarkdown(content), /- https:\/\/fake\.invalid\/leida/);
  const invalid = fence.replace(url, 'file:///tmp/no');
  assert.deepEqual(splitBlocks(invalid), [invalid]);
});

const settled = () => new Promise((resolve) => setTimeout(resolve, 5));

/** Host de prueba: guarda mensajes por chat y deja cada respuesta abierta hasta que la prueba la cierra. */
function host(ids: string[]) {
  const stored: Record<string, Message[]> = Object.fromEntries(ids.map((id) => [id, []]));
  const open: Record<string, { write(text: string): void; end(content: string): void; fail(code: string): void; detail(text: string): void }> = {};
  const state = { broken: false, cancelled: [] as string[], replies: [] as string[], gate: undefined as Promise<void> | undefined,
    announce: undefined as ((message: Message) => void) | undefined, last: undefined as Message | undefined };
  const add = (id: string, role: Message['role'], content: string): Message => {
    const message = { id: `${id}-${stored[id].length + 1}`, conversation_id: id, ordinal: stored[id].length + 1, role, content } as Message;
    stored[id].push(message);
    return message;
  };
  const api: ConversationApi = {
    list: async () => ids.map((id) => ({ id, title: id, created_at: '', pinned: false, approval: 'manual' }) as Conversation),
    async rename() { throw 'storage'; },
    async search() { return []; },
    async saveMarkdown() { return false; },
    async messages(id) {
      await state.gate;
      if (state.broken) throw 'storage';
      return [...stored[id]];
    },
    create: async () => { throw 'storage'; },
    append: async (id, content) => add(id, 'user', content),
    remove: async () => {},
    attach: async () => {},
    pin: async () => { throw 'storage'; },
    approve: async () => { throw 'storage'; },
    reply: (id, write, detail) => new Promise((resolve, reject) => {
      state.replies.push(id);
      open[id] = { write, detail, end: (content) => resolve(state.last = add(id, 'assistant', content)), fail: reject };
    }),
    cancelReply: async (id) => { state.cancelled.push(id); },
    watchMessages: async (listen) => { state.announce = listen; return () => {}; },
  };
  return { api, open, state, stored, add };
}

async function opened(ids = ['a', 'b']) {
  const backend = host(ids);
  const sync = new ConversationSync(backend.api);
  await sync.start();
  return { ...backend, sync };
}

test('renombrar recorta el título, rechaza el vacío y actualiza solo la fila guardada', async () => {
  const { api, sync } = await opened();
  const calls: string[][] = [];
  api.rename = async (id, title) => {
    calls.push([id, title]);
    return { ...sync.items[1], title };
  };
  assert.equal(await sync.rename('b', ' \n\t '), 'invalid_input');
  assert.equal(await sync.rename('b', 'x'.repeat(201)), 'invalid_input');
  assert.deepEqual(calls, []);
  assert.equal(await sync.rename('b', '  Reunión  '), undefined);
  assert.deepEqual(calls, [['b', 'Reunión']]);
  assert.deepEqual(sync.items.map(({ id, title }) => [id, title]), [['a', 'a'], ['b', 'Reunión']]);
  assert.equal(sync.selected, 'a');
});

test('exporta todo el historial con autor y fecha, sin bloques internos, claves ni ids de propuesta', async () => {
  const { api, sync, add } = await opened();
  const archived = add('a', 'user', '**Reunión**');
  archived.created_at = '2026-12-31T12:00:00Z';
  add('a', 'system', 'dato-interno');
  const card = '```boetos-proposal\n{"id":"id-propuesta","kind":"action","title":"Preparar informe","rows":[{"label":"Token","value":"valor-secreto"}],"secrets":["API_KEY"],"buttons":["once"]}\n```';
  const diagram = '```mermaid\nflowchart TD\n A --> B\n```';
  add('a', 'assistant', `${card}\n\n${diagram}\n\n~~~boetos-unknown\r\nclave-interna\r\n~~~`);
  for (let n = 0; n < PAGE; n++) add('a', 'user', 'Otro mensaje');
  const sent: string[] = [];
  api.saveMarkdown = async (text) => { sent.push(text); return true; };
  assert.equal(await sync.exportMarkdown({ ...sync.items[0], title: 'Equipo', created_at: '2026-12-31T11:00:00Z' }), true);
  assert.match(sent[0], /^# Equipo\n\nConversación creada: 2026-12-31T11:00:00Z/);
  assert.match(sent[0], /## Usuario · 2026-12-31T12:00:00Z\n\n\*\*Reunión\*\*/);
  assert.match(sent[0], /## Boetos · Fecha desconocida/);
  assert.ok(sent[0].includes('Preparar informe'));
  assert.ok(sent[0].includes(diagram));
  assert.doesNotMatch(sent[0], /boetos-|id-propuesta|valor-secreto|API_KEY|clave-interna|dato-interno/);
  api.saveMarkdown = async () => false;
  assert.equal(await sync.exportMarkdown(sync.items[0]), false);
});

test('un mensaje con imágenes se copia con su cantidad y sin el bloque interno', () => {
  const block = '```boetos-images\n{"images":[{"id":"a1","mime":"image/png"}]}\n```';
  const copied = conversationMessageMarkdown(`mirá\n\n${block}`);
  assert.match(copied, /^mirá[\s\S]*\[img × 1\]/);
  assert.doesNotMatch(copied, /boetos|a1/);
  assert.match(conversationMessageMarkdown(block), /\[img × 1\]/);
});

test('copiar el mensaje conserva el Markdown ordinario y omite una tarjeta truncada', () => {
  const markdown = '**Código**\r\n\r\n````text\r\n```boetos-change\r\n````\r\n';
  assert.equal(conversationMessageMarkdown(markdown), markdown);
  assert.equal(conversationMessageMarkdown(`${markdown}\r\n\`\`\`boetos-change\r\nid-secreto`), `${markdown}\r\n`);
});

test('saltar a una coincidencia antigua abre una ventana acotada', async () => {
  const { api, add } = await opened();
  const oldest = add('a', 'user', 'Reunión');
  for (let n = 0; n < 100; n++) add('a', 'user', 'Más reciente');
  const sync = new ConversationSync(api);
  await sync.start();
  assert.equal(sync.showMatch(oldest.id), true);
  assert.equal(sync.shown[0].id, oldest.id);
  assert.equal(sync.shown.length, PAGE);
  assert.equal(sync.later, 101 - PAGE);
  sync.showLatest();
  assert.equal(sync.later, 0);
  assert.equal(sync.shown.at(-1)?.ordinal, 101);
});

test('el parcial detenido reemplaza al borrador y conserva su estado al volver al chat', async () => {
  const { api, add, sync, stored } = await opened();
  api.reply = async (id, write) => {
    write('A medio escribir');
    return Object.assign(add(id, 'assistant', 'A medio escribir'), {
      status: 'stopped' as const,
      reply_to: stored[id][0].id,
    });
  };
  await sync.send('Una pregunta');
  await settled();
  assert.equal(sync.draft, '');
  assert.equal(sync.rows.at(-1)?.message?.status, 'stopped');
  assert.equal(sync.error, undefined);
  await sync.select('b');
  await sync.select('a');
  assert.equal(sync.repeatable?.content, 'A medio escribir');
  assert.equal(sync.repeatable?.status, 'stopped');
});

test('repetir una respuesta fallida no vuelve a agregar la pregunta y deja elegir sus versiones', async () => {
  const { api, add, sync, stored } = await opened();
  const calls: (string | undefined)[] = [];
  api.reply = async (id, _write, detail, previous) => {
    calls.push(previous);
    if (!previous) detail('detalle de red');
    return Object.assign(add(id, 'assistant', previous ? 'Otra versión' : 'Texto incompleto'), {
      status: previous ? 'complete' as const : 'failed' as const,
      reply_to: stored[id][0].id,
      error_code: previous ? null : 'chat_unavailable',
    });
  };
  await sync.send('Una pregunta');
  await settled();
  const failed = sync.repeatable!;
  assert.equal(failed.status, 'failed');
  assert.equal(sync.error, 'chat_unavailable');
  assert.equal(sync.errorDetail, 'detalle de red');
  await sync.repeat(failed);
  assert.equal(sync.error, undefined);
  assert.deepEqual(calls, [undefined, failed.id]);
  assert.equal(stored.a.filter((message) => message.role === 'user').length, 1);
  const latest = sync.repeatable!;
  assert.equal(sync.rows.length, 2);
  assert.deepEqual(sync.rows.at(-1)?.version, { index: 1, ids: [failed.id, latest.id] });
  sync.showVersion(failed.id);
  assert.equal(sync.rows.at(-1)?.message?.content, 'Texto incompleto');
  sync.showVersion(latest.id);
  assert.equal(sync.rows.at(-1)?.message?.content, 'Otra versión');
  assert.equal(sync.showMatch(failed.id), true);
  assert.equal(sync.rows.at(-1)?.message?.id, failed.id);
});

test('el pedido de aviso no cuenta como otro intento y solo se reenvía si se confirma', async () => {
  const { api, add, sync } = await opened();
  const user = add('a', 'user', 'Una pregunta');
  const prior = Object.assign(add('a', 'assistant', 'Ya hice un cambio'), {
    reply_to: user.id,
    status: 'complete' as const,
  });
  await sync.select('b');
  await sync.select('a');
  const calls: boolean[] = [];
  api.reply = async (id, _write, _detail, previous, confirmed) => {
    assert.equal(previous, prior.id);
    calls.push(confirmed === true);
    if (!confirmed) throw 'repeat_confirmation_required';
    return Object.assign(add(id, 'assistant', 'Otra versión'), {
      reply_to: user.id,
      status: 'complete' as const,
    });
  };
  assert.equal(await sync.repeat(prior), true);
  assert.equal(sync.error, undefined);
  assert.equal(sync.finished, undefined);
  assert.equal(sync.repeatable?.id, prior.id);
  assert.equal(await sync.repeat(prior, true), false);
  assert.deepEqual(calls, [false, true]);
  assert.equal(sync.rows.at(-1)?.message?.content, 'Otra versión');
});

test('una respuesta sigue en su chat aunque se pase a otro', async () => {
  const { sync, open, state } = await opened();
  await sync.send('hola');
  open.a.write('Primera ');
  await sync.select('b');
  assert.equal(sync.replying, false);
  assert.equal(sync.draft, '');
  open.a.write('parte');
  // El otro chat no está trabado: responde a la vez.
  assert.equal(await sync.send('otra cosa'), true);
  assert.deepEqual(state.replies, ['a', 'b']);
  open.b.write('De b');
  assert.equal(sync.draft, 'De b');
  await sync.select('a');
  assert.equal(sync.draft, 'Primera parte');
  open.b.end('Listo b');
  await settled();
  assert.deepEqual(sync.messages.map((message) => message.content), ['hola']);
  assert.equal(sync.unread.b, true);
  await sync.select('b');
  assert.equal(sync.unread.b, undefined);
  assert.equal(sync.messages.at(-1)?.content, 'Listo b');
});

test('el error y la detención son del chat que respondía', async () => {
  const { sync, open, state } = await opened();
  await sync.send('hola');
  await sync.select('b');
  sync.cancelReply();
  assert.deepEqual(state.cancelled, [], 'este chat no está respondiendo');
  open.a.fail('timeout');
  await settled();
  assert.equal(sync.error, undefined);
  await sync.select('a');
  assert.equal(sync.error, 'timeout');
  await sync.send('de nuevo');
  assert.equal(sync.error, undefined);
  sync.cancelReply();
  assert.deepEqual(state.cancelled, ['a']);
  open.a.fail('cancelled');
  await settled();
  assert.equal(sync.error, undefined, 'detenerla no es una falla');
});

test('si no carga un chat no quedan los mensajes del anterior y se puede reintentar', async () => {
  const { sync, add, state } = await opened();
  add('b', 'user', 'de b');
  await sync.send('de a');
  state.broken = true;
  await sync.select('b');
  assert.deepEqual([sync.messages.length, sync.loadFailed, sync.loading], [0, true, false]);
  assert.equal(await sync.send('a ciegas'), false);
  assert.deepEqual(state.replies, ['a']);
  state.broken = false;
  await sync.reload();
  assert.equal(sync.loadFailed, false);
  assert.deepEqual(sync.messages.map((message) => message.content), ['de b']);
});

test('un chat nuevo se crea al enviar y toma el título del mensaje', async () => {
  const { sync, api, state } = await opened();
  const titles: string[] = [];
  api.create = async (title) => {
    titles.push(title);
    return { id: 'b', title, created_at: '', pinned: false, approval: 'manual' } as Conversation;
  };
  sync.startNew();
  assert.deepEqual([sync.selected, sync.messages.length, titles.length], [undefined, 0, 0]);
  assert.equal(await sync.send('Plan del viaje'), true);
  assert.deepEqual([titles, state.replies], [['Plan del viaje'], ['b']]);
});

test('una carga lenta no pisa el chat que se abrió después', async () => {
  const { sync, add, state } = await opened(['a', 'b', 'c']);
  add('b', 'user', 'de b');
  add('c', 'user', 'de c');
  let release = () => {};
  state.gate = new Promise((resolve) => { release = resolve; });
  const slow = sync.select('b');
  state.gate = undefined;
  await sync.select('c');
  release();
  await slow;
  assert.deepEqual([sync.selected, sync.loading, sync.messages[0].content], ['c', false, 'de c']);
});

test('el largo de un mensaje se mide en bytes y se avisa', async () => {
  const { sync } = await opened();
  // 40.000 caracteres, pero 80.000 bytes.
  assert.equal(await sync.send('ñ'.repeat(40_000)), false);
  assert.equal(sync.error, 'message_too_long');
  assert.equal(await sync.send('n'.repeat(40_000)), true);
  assert.equal(sync.error, undefined);
});

test('el agente sigue recién cuando se decidieron todas las tarjetas del mensaje', async () => {
  const { sync, open, state } = await opened();
  const card = (id: string) => `\`\`\`boetos-proposal\n${JSON.stringify({ id, kind: 'action', title: id, rows: [], warning: '', secrets: [], assign: null, buttons: ['once', 'reject'] })}\n\`\`\``;
  const decide = (proposal: string) => sync.resolve('a', { proposal, decision: 'once', ok: true, text: 'Hecho' });
  await sync.send('dos cosas');
  // Una se decide mientras todavía escribe: espera su turno.
  await decide('p1');
  assert.equal(sync.messages.length, 1);
  open.a.end(`${card('p1')}\n\n${card('p2')}`);
  await settled();
  assert.deepEqual(state.replies, ['a']);
  await sync.select('b');
  await decide('p2');
  await settled();
  assert.deepEqual(state.replies, ['a', 'a'], 'sigue aunque se esté mirando otro chat');
});

test('lo que la persona detiene queda registrado y el agente no sigue solo', async () => {
  const { sync, open, state } = await opened();
  const card = `\`\`\`boetos-proposal\n${JSON.stringify({ id: 'p1', kind: 'action', title: 'p1', rows: [], warning: '', secrets: [], assign: null, buttons: ['once', 'reject'] })}\n\`\`\``;
  await sync.send('corré esto');
  open.a.end(card);
  await settled();
  await sync.resolve('a', { proposal: 'p1', decision: 'once', ok: false, text: 'Detenido', stopped: true });
  await settled();
  assert.deepEqual(state.replies, ['a']);
  assert.equal(resolutionOf(sync.messages.at(-1)!.content)?.stopped, true);
});

test('un chat largo dibuja lo último y suma lo anterior de a tandas', async () => {
  const { api, add } = host(['a', 'b']);
  for (let n = 1; n <= PAGE * 2 + 5; n += 1) add('a', 'user', `m${n}`);
  add('b', 'user', 'corto');
  const sync = new ConversationSync(api);
  await sync.start();
  assert.equal(sync.messages.length, PAGE * 2 + 5);
  assert.deepEqual([sync.shown.length, sync.shown[0].content, sync.earlier], [PAGE, `m${PAGE + 6}`, PAGE + 5]);
  // Un mensaje nuevo se agrega abajo sin sacar el de arriba.
  await sync.send('nuevo');
  await settled();
  assert.equal(sync.shown[0].content, `m${PAGE + 6}`);
  assert.ok(sync.shown.some((message) => message.content === 'nuevo'));
  sync.showEarlier();
  assert.equal(sync.earlier, PAGE + 5 - STEP);
  while (sync.earlier) sync.showEarlier();
  assert.equal(sync.shown[0].content, 'm1');
  await sync.select('b');
  assert.deepEqual([sync.shown.length, sync.earlier], [1, 0]);
  sync.stop();
});

test('la respuesta que termina conserva la fila de su borrador y nunca aparece dos veces', async () => {
  const { sync, open, state, add } = await opened();
  await sync.send('hola');
  open.a.write('Listo');
  const draft = sync.rows.at(-1)!;
  assert.deepEqual([sync.rows.length, draft.message], [2, undefined]);
  // Lo que otro agente deja en este chat mientras tanto se ve, sin tocar el borrador.
  state.announce!(add('a', 'assistant', 'Aviso de un agente'));
  assert.equal(sync.rows.at(-2)!.message?.content, 'Aviso de un agente');
  assert.equal(sync.rows.at(-1)!.key, draft.key);
  // El host avisa la respuesta guardada antes de que termine el pedido: todavía es el borrador.
  open.a.end('Listo');
  state.announce!(state.last!);
  await settled();
  const last = sync.rows.at(-1)!;
  assert.deepEqual([sync.rows.length, last.key, last.message?.content], [3, draft.key, 'Listo']);
  assert.equal(new Set(sync.rows.map((row) => row.key)).size, 3);
  // Y no arrastra su clave a la respuesta siguiente.
  await sync.send('otra');
  assert.notEqual(sync.rows.at(-1)!.key, draft.key);
});

test('el motivo técnico de un fallo queda en su chat, llegue antes o después del rechazo', async () => {
  const { sync, open } = await opened();
  await sync.send('hola');
  open.a.detail('causa=empty_reply');
  open.a.fail('chat_empty_reply');
  await settled();
  assert.deepEqual([sync.error, sync.errorDetail], ['chat_empty_reply', 'causa=empty_reply']);
  await sync.select('b');
  assert.equal(sync.errorDetail, undefined);
  await sync.send('otra');
  open.b.fail('timeout');
  await settled();
  assert.equal(sync.errorDetail, undefined);
  open.b.detail('http=-');
  assert.equal(sync.errorDetail, 'http=-');
  // Un intento nuevo empieza limpio.
  await sync.send('de nuevo');
  assert.equal(sync.errorDetail, undefined);
});

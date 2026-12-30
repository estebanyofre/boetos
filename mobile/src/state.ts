/** Estado de la conversación abierta en el teléfono, sin DOM ni IPC. */

import type { ProposalBlock } from '../../src/shared/proposals';

export interface Message {
  id: string;
  chat: string;
  role: string;
  content: string;
  ordinal: number;
}

/** Cuándo pide permiso el agente, igual que en el panel. */
export type Approval = 'manual' | 'semi_automatic' | 'automatic';
export const APPROVALS: readonly Approval[] = ['manual', 'semi_automatic', 'automatic'];

export interface Chat {
  id: string;
  title: string;
  approval: Approval;
  /** Id de su proyecto en la PC; vacío si no tiene. */
  project: string;
}

export interface Project {
  id: string;
  name: string;
}

/** Lo que la PC manda al abrir la app. */
export interface Overview {
  chats: Chat[];
  projects: Project[];
  default_approval: Approval;
}

/** Lo que manda la PC mientras contesta. */
export type Progress = { kind: 'accepted'; message: Message } | { kind: 'text'; text: string };

export interface Conversation {
  /** `null` es un chat nuevo que la PC todavía no creó. */
  chat: string | null;
  messages: Message[];
  /** Respuesta en curso. */
  draft: string;
  sending: boolean;
}

interface NewChat {
  approval: Approval;
  project: string;
}

export interface Room {
  conversation: Conversation;
  config: NewChat;
  text: string;
  earlier: boolean;
  waitingForText: boolean;
  sendError: unknown;
  /** Id por texto que la PC aún no confirmó; se reutiliza al reintentar. */
  pending: Record<string, string>;
}

/** Vive en memoria durante la vinculación; bloquear solo oculta el chat seleccionado. */
export interface ChatSession {
  rooms: Record<string, Room>;
  selected: Room | null;
  /** Las respuestas tardías de una sesión que se cerró no deben repoblar la vista. */
  expired?: true;
}

export interface ParkedDrafts {
  rooms: Record<string, Room>;
  /** Clave en `rooms`, para volver a seleccionar el mismo objeto al restaurar. */
  selectedKey: string | null;
}

/**
 * Invalida la sesión abierta y descarta su historial, progreso y avisos. Devuelve una copia
 * aparte con solo el chat seleccionado, la configuración, los borradores y sus envíos pendientes
 * para restaurarlos después de autenticar. No escribe nada en disco.
 */
export function parkDrafts(session: ChatSession): ParkedDrafts {
  session.expired = true;
  const parked: ParkedDrafts = { rooms: {}, selectedKey: null };
  for (const [key, room] of Object.entries(session.rooms)) {
    room.conversation = open(room.conversation.chat);
    room.earlier = room.waitingForText = false;
    room.sendError = null;
    const draft = { ...room, config: { ...room.config }, pending: { ...room.pending } };
    parked.rooms[key] = draft;
    if (room === session.selected) parked.selectedKey = key;
    room.text = '';
    room.pending = {};
  }
  return parked;
}

/** Selecciona un chat guardado o el borrador de chat nuevo del proyecto `of` (vacío: ninguno). */
export function selectRoom(session: ChatSession, chat: Chat | null, approval: Approval, of = ''): Room {
  const key = chat ? `chat:${chat.id}` : `new:${of}`;
  session.rooms[key] ??= {
    conversation: open(chat?.id ?? null),
    config: { approval: chat?.approval ?? approval, project: chat?.project ?? of },
    text: '', earlier: false, waitingForText: false, sendError: null, pending: {},
  };
  const room = session.rooms[key]!;
  session.selected = room;
  return room;
}

interface SendTransport {
  create(config: NewChat & { title: string }): Promise<Chat>;
  send(chat: string, text: string, requestId: string, update: (event: Progress) => void): Promise<Message>;
  created?(chat: Chat): void;
  updated?(): void;
}

/**
 * Envía el texto de `room` o unas `answers` sin depender del chat que esté seleccionado.
 * Retiene el texto hasta que la PC lo confirme y conserva el id al reintentar el mismo envío.
 * Devuelve la respuesta, o `undefined` si no había qué enviar, el chat estaba ocupado o se
 * cerró la sesión. En ese último caso no vuelve a cargar ni modificar la vista.
 * Si el transporte falla, deja el error en su chat y lo propaga para que la UI pueda avisar.
 */
export async function sendMessage(
  session: ChatSession, room: Room, transport: SendTransport, answers?: string,
): Promise<Message | undefined> {
  const content = answers ?? room.text.trim();
  if (!content || room.conversation.sending || session.expired) return;
  const key = `text:${content}`;
  const fromComposer = answers === undefined;
  room.conversation = start(room.conversation);
  room.waitingForText = fromComposer;
  room.sendError = null;
  let settled = false;
  /** Consume el borrador solo una vez, incluso si llegan tanto la confirmación como la respuesta. */
  function confirm() {
    delete room.pending[key];
    if (room.waitingForText) room.text = '';
    room.waitingForText = false;
  }
  try {
    let chat = room.conversation.chat;
    if (chat === null) {
      const created = await transport.create({ ...room.config, title: titleOf(content) });
      if (session.expired) return;
      chat = created.id;
      room.conversation = { ...room.conversation, chat };
      session.rooms[`chat:${chat}`] = room;
      const previous = Object.keys(session.rooms).find((at) => at.startsWith('new:') && session.rooms[at] === room);
      if (previous) delete session.rooms[previous];
      transport.created?.(created);
    }
    const requestId = room.pending[key] ??= crypto.randomUUID();
    const reply = await transport.send(chat, content, requestId, (event) => {
      if (settled || session.expired) return;
      if (event.kind === 'accepted') confirm();
      room.conversation = progress(room.conversation, event);
      transport.updated?.();
    });
    if (session.expired) return;
    confirm();
    room.conversation = done(room.conversation, reply);
    return reply;
  } catch (failure) {
    if (session.expired) return;
    room.conversation = failed(room.conversation);
    room.sendError = failure;
    throw failure;
  } finally {
    settled = true;
    room.waitingForText = false;
  }
}

/** Cuánta voz se usa: nada, leer las respuestas, o leer y dictar sin tocar la pantalla. */
export type VoiceMode = 'off' | 'read' | 'free';
export const VOICE_MODES: readonly VoiceMode[] = ['off', 'read', 'free'];

export function open(chat: string | null, messages: Message[] = []): Conversation {
  return { chat, messages, draft: '', sending: false };
}

/** Título de un chat nuevo: hasta 60 caracteres Unicode de la primera línea del mensaje. */
export function titleOf(text: string): string {
  return Array.from(text.trim().split('\n', 1)[0]).slice(0, 60).join('');
}

/** Los chats por proyecto, cada proyecto en su lugar y al final los que no tienen ninguno. */
export function grouped(overview: Overview): { id: string; name: string; chats: Chat[] }[] {
  const known = overview.projects.map((id) => id.id);
  return [
    ...overview.projects.map((project) => ({
      id: project.id,
      name: project.name,
      chats: overview.chats.filter((chat) => chat.project === project.id),
    })),
    {
      id: '',
      name: '',
      chats: overview.chats.filter((chat) => !known.includes(chat.project)),
    },
  ];
}

/** Tarjetas que se deciden desde el teléfono: acciones y llamadas a herramientas, sin claves. */
export function phoneDecidable(block: ProposalBlock): boolean {
  return (block.kind === 'action' || block.kind === 'mcp_call') && block.secrets.length === 0
    && block.buttons.includes('once') && block.buttons.includes('reject');
}

/** Suma un mensaje una sola vez y lo deja en su posición. */
function withMessage(messages: Message[], message: Message): Message[] {
  return [...messages.filter((item) => item.id !== message.id), message].sort((a, b) => a.ordinal - b.ordinal);
}

export function start(state: Conversation): Conversation {
  return { ...state, sending: true, draft: '' };
}

export function progress(state: Conversation, event: Progress): Conversation {
  if (event.kind === 'text') return { ...state, draft: state.draft + event.text };
  return { ...state, chat: event.message.chat, messages: withMessage(state.messages, event.message) };
}

export function done(state: Conversation, reply: Message): Conversation {
  return { chat: reply.chat, messages: withMessage(state.messages, reply), draft: '', sending: false };
}

/** El envío falló o se cortó: lo parcial se descarta; la PC tiene la versión buena. */
export function failed(state: Conversation): Conversation {
  return { ...state, draft: '', sending: false };
}

/** Mientras llega la respuesta, un bloque del agente sin cerrar no se muestra a medias. */
export function visibleDraft(draft: string): string {
  return draft.replace(/```boetos-[a-z]+(?![\s\S]*?```)[\s\S]*$/, '').trimEnd();
}

/** El texto de una respuesta para leer en voz alta: sin herramientas, código ni signos de Markdown. */
export function speakable(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/^> ? .*$/gm, '')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/https?:\/\/\S+/g, '')
    .replace(/^\s*\|?[\s:|-]+\|[\s:|-]*$/gm, '')
    .replace(/^\s{0,3}(#{1,6}|>|[-*+]|\d+\.)\s+/gm, '')
    .replace(/[*_`~]/g, '')
    .replace(/\|/g, ', ')
    .replace(/[ \t]+/g, ' ')
    .replace(/\n{2,}/g, '\n')
    .trim();
}

/** Suma lo dictado a lo que ya estaba escrito. */
export function dictated(before: string, heard: string): string {
  return [before.trim(), heard.trim()].filter(Boolean).join(' ');
}

/** Tiempo en segundo plano, en milisegundos, antes de pedir huella o PIN otra vez. */
export const LOCK_AFTER_MS = 60_000;

/**
 * Arma un único plazo al pasar a segundo plano. `expire` se llama una sola vez, al vencer allí
 * o en `show` si Android suspendió el temporizador. Volver antes o llamar a `cancel` lo anula.
 */
export function backgroundLock(expire: () => void) {
  let deadline: number | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;

  /** Borra el plazo y su temporizador, sin disparar el bloqueo. */
  function cancel() {
    clearTimeout(timer);
    deadline = null;
  }

  /** Consume el plazo antes de ejecutar el bloqueo, incluso si se vuelve en ese instante. */
  function finish() {
    if (deadline === null) return;
    cancel();
    expire();
  }

  return {
    /** Inicia el plazo solo al primer aviso de que la vista quedó oculta. */
    hide() {
      if (deadline !== null) return;
      deadline = Date.now() + LOCK_AFTER_MS;
      timer = setTimeout(finish, LOCK_AFTER_MS);
    },
    /** Comprueba el reloj aunque el temporizador todavía no haya podido ejecutarse. */
    show() {
      if (deadline !== null && Date.now() >= deadline) finish();
      else cancel();
    },
    cancel,
  };
}

/** Un recordatorio pendiente de la PC. */
export interface Reminder {
  id: number;
  text: string;
  /** Segundos Unix. */
  at: number;
}

/**
 * Qué alarmas quitar y cuáles dejar programadas, dado lo que había y lo que dice la PC. `now` en
 * milisegundos. Una que está por sonar (menos de un minuto) no se quita: la PC pudo darla por
 * sonada un instante antes que el teléfono.
 */
export function reminderChanges(had: Reminder[], wanted: Reminder[], now: number) {
  const upcoming = wanted.filter((item) => item.at * 1000 > now);
  const stale = had
    .filter((old) => old.at * 1000 > now + 60_000 && !upcoming.some((item) => item.id === old.id))
    .map((old) => old.id);
  return { stale, upcoming };
}

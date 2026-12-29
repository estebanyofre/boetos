/** Estado de la conversación abierta en el teléfono, sin DOM ni IPC. */

export interface Message {
  id: string;
  chat: string;
  role: string;
  content: string;
  ordinal: number;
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

export function open(chat: string | null, messages: Message[] = []): Conversation {
  return { chat, messages, draft: '', sending: false };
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
    .replace(/^> ⚙ .*$/gm, '')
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

/** Si la app estuvo en segundo plano más de esto, pide huella o PIN otra vez. */
export const LOCK_AFTER_MS = 60_000;

export function mustLock(hiddenAt: number | null, now: number): boolean {
  return hiddenAt !== null && now - hiddenAt > LOCK_AFTER_MS;
}

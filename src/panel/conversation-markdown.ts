import type { Conversation, Message } from '../shared/ipc.generated';
import { blocksAsText, splitBlocks } from '../shared/questions';

/**
 * Conserva el Markdown de un mensaje y convierte las tarjetas a prosa. Si un bloque
 * reservado no se puede convertir (malformado, incompleto o desconocido), omite su
 * carga. No toca los bloques de código ordinario, incluidos los diagramas.
 */
export function conversationMessageMarkdown(content: string): string {
  const fences = /^ {0,3}(`{3,}|~{3,})[ \t]*([^\r\n]*)\r?(?:\n|$)/gm;
  let open: { marker: string; language: string; index: number; end: number } | undefined;
  let from = 0;
  const result: string[] = [];
  for (const match of content.matchAll(fences)) {
    const [, marker, info] = match;
    const index = match.index;
    if (!open) {
      open = { marker, language: info.trim().split(/\s+/, 1)[0].toLowerCase(), index, end: index + match[0].length };
    } else if (marker.startsWith(open.marker) && !info.trim()) {
      if (open.language.startsWith('boetos-')) {
        const body = content.slice(open.end, index).trim();
        const canonical = `\`\`\`${open.language}\n${body}\n\`\`\``;
        const segments = splitBlocks(canonical);
        const wholeBlock = open.language === 'boetos-images' || (segments.length === 1 && typeof segments[0] !== 'string');
        result.push(content.slice(from, open.index), wholeBlock ? `\n${blocksAsText(canonical, true)}\n\n` : '');
        from = index + match[0].length;
      }
      open = undefined;
    }
  }
  result.push(content.slice(from, open?.language.startsWith('boetos-') ? open.index : undefined));
  return result.join('');
}

/** Genera el archivo Markdown en orden cronológico, sin metadatos del agente ni mensajes internos. */
export function conversationMarkdown(
  conversation: Conversation,
  messages: readonly Message[],
  labels: { user: string; assistant: string; created: string; unknownDate: string; stopped: string; failed: string },
): string {
  const title = conversation.title.replace(/\s+/g, ' ').replace(/[\\`*_{}\[\]()#+.!|<>~]/g, '\\$&');
  const sections = [`# ${title}`, `${labels.created}: ${conversation.created_at}`];
  for (const message of messages) {
    if (message.role === 'system') continue;
    const content = conversationMessageMarkdown(message.content);
    const state = message.status === 'stopped' || message.status === 'failed' ? ` · ${labels[message.status]}` : '';
    if (!content.trim() && !state) continue;
    sections.push(`## ${labels[message.role]} · ${message.created_at ?? labels.unknownDate}${state}\n\n${content}`);
  }
  return `${sections.join('\n\n')}\n`;
}

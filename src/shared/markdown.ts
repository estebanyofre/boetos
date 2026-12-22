// Markdown seguro: `marked` solo como lexer. Produce un árbol de datos, nunca HTML.
// `Markdown.svelte` lo pinta con nodos de Svelte: no hay enlaces, imágenes ni HTML activo.
import { lexer, type Token } from 'marked';

export type { MarkedToken, Token, Tokens } from 'marked';

/**
 * Árbol de bloques (GFM) de un texto del modelo. Si el lexer falla, devuelve el texto
 * entero como un párrafo, para que un mensaje raro nunca deje el chat en blanco.
 */
export function parseMarkdown(source: string): Token[] {
  try {
    return lexer(source, { gfm: true });
  } catch {
    return [{ type: 'paragraph', raw: source, text: source, tokens: [{ type: 'text', raw: source, text: source }] }];
  }
}

const entities: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0' };

/**
 * Traduce las entidades HTML que el lexer deja tal cual (`&amp;`, `&#39;`…). El resultado
 * se pinta siempre como texto, así que decodificar no puede crear marcado.
 */
export function decodeEntities(text: string): string {
  return text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (match, name: string) => {
    if (name[0] !== '#') return entities[name] ?? match;
    const code = name[1].toLowerCase() === 'x' ? parseInt(name.slice(2), 16) : Number(name.slice(1));
    return code <= 0x10ffff ? String.fromCodePoint(code) : match;
  });
}

/**
 * `true` si el bloque de código delimitado ya tiene su cierre. `raw` es el texto del
 * bloque tal como lo entrega el lexer. Sirve para no dibujar un diagrama a medio escribir.
 */
export function isClosedFence(raw: string): boolean {
  const lines = raw.trimEnd().split('\n');
  const open = /^ {0,3}(`{3,}|~{3,})/.exec(lines[0]);
  if (!open || lines.length < 2) return false;
  const close = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(lines[lines.length - 1]);
  return !!close && close[1].startsWith(open[1]);
}

// Markdown seguro: `marked` solo como lexer. Produce un árbol de datos, nunca HTML.
// `Markdown.svelte` lo pinta con nodos de Svelte: no hay enlaces, imágenes ni HTML activo.
import { lexer, type Token, type TokensList } from 'marked';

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

/**
 * Analizador para un texto que crece, como una respuesta en curso. Devuelve lo mismo que
 * `parseMarkdown`, pero si el texto continúa al anterior conserva los bloques ya cerrados —los
 * mismos objetos, para que no se vuelvan a dibujar— y analiza solo desde el último. Cada
 * mensaje necesita el suyo: recuerda el texto anterior.
 */
export function growingParser(): (source: string) => Token[] {
  let before = '';
  /** Bloques que ya no cambian y el texto que ocupan. */
  let closed: Token[] = [];
  let kept = '';
  /** Lo anterior tenía una definición `[id]: url`, que puede cambiar cualquier otro bloque. */
  let linked = false;
  return (source) => {
    const grew = !linked && before !== '' && source.startsWith(before);
    if (!grew) {
      closed = [];
      kept = '';
    }
    before = source;
    let tail = parseMarkdown(source.slice(kept.length));
    linked = definesLinks(tail);
    if (linked && closed.length) {
      closed = [];
      kept = '';
      tail = parseMarkdown(source);
    }
    const tokens = [...closed, ...tail];
    if (linked) return tokens;
    // El último bloque puede seguir creciendo, y uno recién empezado puede terminar siendo parte del
    // anterior: se corta solo tras una línea en blanco y con al menos una línea completa después.
    let last = tail.length - 1;
    let rest = tail[last]?.raw ?? '';
    while (last > 0 && !(tail[last].type !== 'space' && rest.trimStart().includes('\n') && /\n[ \t]*\n$/.test(tail[last - 1].raw))) {
      rest = tail[--last].raw + rest;
    }
    const ready = tail.slice(0, Math.max(0, last));
    const text = ready.map((token) => token.raw).join('');
    // Si el analizador normalizó algo (tabulaciones, saltos de Windows), no se sabe dónde cortar.
    if (text && source.startsWith(text, kept.length)) {
      closed = [...closed, ...ready];
      kept += text;
    }
    return tokens;
  };
}

/** `true` si el texto define enlaces por referencia, a cualquier profundidad. */
const definesLinks = (tokens: Token[]) => Object.keys((tokens as Partial<TokensList>).links ?? {}).length > 0;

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

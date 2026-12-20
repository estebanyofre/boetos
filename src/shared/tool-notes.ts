/** Un tramo de un mensaje: texto del agente o nota de una herramienta que usó. */
export type Segment = { kind: 'text'; text: string } | { kind: 'tool'; label: string };

const TOOL_LINE = /^> \u2699 (.+)$/;

/**
 * Separa las notas de herramientas (`> ⚙ descripción`, una por línea) del texto del agente.
 * Las notas se dibujan aparte y no se leen en voz alta; el resto sigue siendo Markdown.
 */
export function splitToolNotes(content: string): Segment[] {
  const out: Segment[] = [];
  let text: string[] = [];
  const flush = () => {
    const joined = text.join('\n').trim();
    if (joined) out.push({ kind: 'text', text: joined });
    text = [];
  };
  for (const line of content.split('\n')) {
    const match = TOOL_LINE.exec(line.trimEnd());
    if (match) {
      flush();
      out.push({ kind: 'tool', label: match[1] });
    } else text.push(line);
  }
  flush();
  return out;
}

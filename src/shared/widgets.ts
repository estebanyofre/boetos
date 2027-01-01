/**
 * Componentes declarativos que el agente puede poner en una respuesta (bloque
 * ```` ```boetos-widget ````). Son datos, nunca HTML: acá se validan y se recortan a topes, y
 * `Widget.svelte` los dibuja (ADR-0035).
 */

export type Series = { name: string; values: number[] };
export type Field = {
  label: string;
  kind: 'text' | 'number' | 'choice' | 'range';
  options: string[];
  min: number;
  max: number;
  value: string;
};
export type Widget =
  | { type: 'bar' | 'line' | 'pie'; title: string; labels: string[]; series: Series[] }
  | { type: 'table'; title: string; columns: string[]; rows: (string | number)[][] }
  | { type: 'compare'; title: string; items: { name: string; points: string[]; message: string }[] }
  | { type: 'form'; title: string; fields: Field[]; message: string };

/** Topes: lo que se pase invalida el bloque y se muestra como texto. */
export const LIMITS = { json: 20_000, labels: 24, series: 4, columns: 8, rows: 100, items: 4, points: 8, fields: 8, text: 120, message: 500, number: 1e12 };
/** Componentes que se dibujan por mensaje; el resto queda como texto. */
export const MAX_WIDGETS = 4;

type Raw = Record<string, unknown>;

const text = (value: unknown, max = LIMITS.text): string | null =>
  typeof value === 'string' && value.length <= max ? value : null;
const number = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) && Math.abs(value) <= LIMITS.number ? value : null;

/** La lista entera si tiene de 1 a `max` elementos y todos pasan `item`. */
function list<T>(value: unknown, max: number, item: (entry: unknown) => T | null): T[] | null {
  if (!Array.isArray(value) || value.length < 1 || value.length > max) return null;
  const out = value.map(item);
  return out.every((entry) => entry !== null) ? (out as T[]) : null;
}

function field(value: unknown): Field | null {
  const raw = (value ?? {}) as Raw;
  const label = text(raw.label);
  const kind = raw.kind;
  if (!label || (kind !== 'text' && kind !== 'number' && kind !== 'choice' && kind !== 'range')) return null;
  const options = kind === 'choice' ? list(raw.options, 12, (option) => text(option)) : [];
  const min = number(raw.min) ?? 0;
  const max = number(raw.max) ?? 100;
  if (!options || max < min) return null;
  const initial = number(raw.value)?.toString() ?? text(raw.value) ?? (kind === 'range' ? String(min) : options[0] ?? '');
  return { label, kind, options, min, max, value: initial };
}

function build(raw: Raw): Widget | null {
  const title = text(raw.title ?? '');
  if (title === null) return null;
  const type = raw.type;
  if (type === 'bar' || type === 'line' || type === 'pie') {
    const labels = list(raw.labels, LIMITS.labels, (label) => text(label));
    const series = list(raw.series, type === 'pie' ? 1 : LIMITS.series, (entry) => {
      const one = (entry ?? {}) as Raw;
      const name = text(one.name ?? '');
      const values = list(one.values, LIMITS.labels, number);
      if (name === null || !values || values.length !== labels?.length) return null;
      return type === 'pie' && values.some((v) => v < 0) ? null : { name, values };
    });
    return labels && series ? { type, title, labels, series } : null;
  }
  if (type === 'table') {
    const columns = list(raw.columns, LIMITS.columns, (column) => text(column));
    const rows = list(raw.rows, LIMITS.rows, (row) => {
      const cells = list(row, LIMITS.columns, (cell) => number(cell) ?? text(cell));
      return cells && cells.length === columns?.length ? cells : null;
    });
    return columns && rows ? { type, title, columns, rows } : null;
  }
  if (type === 'compare') {
    const items = list(raw.items, LIMITS.items, (entry) => {
      const one = (entry ?? {}) as Raw;
      const name = text(one.name);
      const points = list(one.points, LIMITS.points, (point) => text(point));
      const message = text(one.message ?? '', LIMITS.message);
      return name && points && message !== null ? { name, points, message } : null;
    });
    return items ? { type, title, items } : null;
  }
  if (type === 'form') {
    const fields = list(raw.fields, LIMITS.fields, field);
    const message = text(raw.message, LIMITS.message);
    return fields && message ? { type, title, fields, message } : null;
  }
  return null;
}

/** El componente del JSON, o `null` si es inválido o pasa algún tope. */
export function parseWidget(json: string): Widget | null {
  if (json.length > LIMITS.json) return null;
  try {
    const value: unknown = JSON.parse(json);
    return value && typeof value === 'object' ? build(value as Raw) : null;
  } catch {
    return null;
  }
}

/** La alternativa en texto: para copiar, exportar, leer en voz alta y lectores de pantalla. */
export function widgetText(widget: Widget): string {
  const head = widget.title ? [widget.title] : [];
  switch (widget.type) {
    case 'table':
      return [...head, widget.columns.join(' | '), ...widget.rows.map((row) => row.join(' | '))].join('\n');
    case 'compare':
      return [...head, ...widget.items.map((item) => `${item.name}: ${item.points.join('; ')}`)].join('\n');
    case 'form':
      return [...head, ...widget.fields.map((f) => f.label)].join('\n');
    default:
      return [...head, ...widget.series.map((serie) => `${serie.name ? `${serie.name}: ` : ''}${widget.labels
        .map((label, index) => `${label} ${serie.values[index]}`).join(', ')}`)].join('\n');
  }
}

/** El mensaje de un formulario: cada `{1}`, `{2}`… se reemplaza por el valor de ese campo. */
export function formMessage(template: string, values: string[]): string {
  return template.replace(/\{(\d+)\}/g, (whole, n) => values[Number(n) - 1]?.slice(0, LIMITS.message) ?? whole);
}

import type { JsonValue, TaskResult } from '../shared/ipc.generated';

// Lectura defensiva del `TaskResult` de una revisión: el contenido llega como JSON abierto y
// sólo se aceptan cadenas y números; todo se pinta como texto.
export type Reference = {
  id: string; path: string; oldPath: string | null; newPath: string | null;
  oldLines: [number, number] | null; newLines: [number, number] | null; truncated: boolean;
};
export type ReviewChange = { title: string; detail: string; refs: string[] };
export type ReviewRisk = { detail: string; refs: string[] };
export type ReviewOmission = { path: string; reason: string; reference: string | null };
export type ReviewWarning = { kind: string; text: string };
export type ParsedReview = {
  summary: string;
  sections: { summary: string; changes: ReviewChange[]; risks: ReviewRisk[] }[];
  references: Record<string, Reference>;
  omissions: ReviewOmission[];
  warnings: ReviewWarning[];
  repairUsed: boolean;
  overBudget: boolean;
};

type Obj = { [key in string]: JsonValue };
const isObj = (value: JsonValue | undefined): value is Obj =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const list = (value: JsonValue | undefined): JsonValue[] => Array.isArray(value) ? value : [];
const text = (value: JsonValue | undefined) => typeof value === 'string' ? value : '';
const strings = (value: JsonValue | undefined) => list(value).filter((v): v is string => typeof v === 'string');
const range = (value: JsonValue | undefined): [number, number] | null =>
  isObj(value) && typeof value.start === 'number' && typeof value.end === 'number' ? [value.start, value.end] : null;

function section(value: JsonValue | undefined) {
  const source = isObj(value) ? value : {};
  return {
    summary: text(source.summary),
    changes: list(source.changes).filter(isObj).map((c) => ({ title: text(c.title), detail: text(c.detail), refs: strings(c.refs) })),
    risks: list(source.risks).filter(isObj).map((r) => ({ detail: text(r.detail), refs: strings(r.refs) })),
  };
}

export function parseReview(result: TaskResult): ParsedReview {
  const raw = isObj(result.result) ? result.result : {};
  const groups = list(raw.groups);
  const sections = (groups.length ? groups : [raw]).map(section).filter((s) => s.summary || s.changes.length || s.risks.length);

  const references: Record<string, Reference> = {};
  for (const item of list(result.references).filter(isObj)) {
    const id = text(item.id);
    if (!id) continue;
    references[id] = {
      id, path: text(item.path) || text(item.new_path) || text(item.old_path),
      oldPath: text(item.old_path) || null, newPath: text(item.new_path) || null,
      oldLines: range(item.old_lines), newLines: range(item.new_lines), truncated: item.truncated === true,
    };
  }

  const omissions = list(result.omissions).filter(isObj).map((o) => ({
    path: text(o.path), reason: text(o.reason), reference: text(o.reference) || null,
  }));

  const validation = isObj(result.validation) ? result.validation : {};
  const reports = [...list(validation.groups), validation.consolidation ?? null].filter(isObj);
  const warnings: ReviewWarning[] = [];
  for (const report of reports) {
    for (const warning of list(report.warnings).filter(isObj)) {
      const kind = text(warning.kind);
      const detail = kind === 'discarded_reference' ? `${text(warning.field)} · ${text(warning.id)}`
        : kind === 'uncited_files' ? strings(warning.paths).join(', ')
        : kind === 'text_too_long' ? `${String(warning.actual)}/${String(warning.limit)}` : '';
      warnings.push({ kind, text: detail });
    }
  }
  return {
    summary: result.summary, sections, references, omissions, warnings,
    repairUsed: validation.repair_used === true, overBudget: validation.consolidation_over_budget === true,
  };
}

export function describeLines(lines: [number, number] | null) {
  if (!lines) return '';
  return lines[0] === lines[1] ? `${lines[0]}` : `${lines[0]}–${lines[1]}`;
}

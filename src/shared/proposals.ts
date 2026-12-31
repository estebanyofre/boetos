/**
 * Propuestas y cambios del agente dentro del chat.
 *
 * Igual que las preguntas (`questions.ts`), viajan como bloques cercados con un JSON de una
 * línea dentro del mensaje, sin migración: el asistente guarda ```` ```boetos-proposal ````
 * (algo que espera la decisión de la persona) y ```` ```boetos-change ```` (un ajuste ya
 * aplicado, con «Deshacer»); el panel responde con un mensaje de la persona que lleva
 * ```` ```boetos-resolution ````. Formato del lado del host: `crates/boetos-tasks/src/orchestration.rs`.
 */

/** Una línea «etiqueta: valor» de una propuesta. */
import type { FileChangeView } from './ipc.generated';

export type ProposalRow = { label: string; value: string };

/** Botones posibles de una propuesta, en el orden en que se muestran. */
export type ProposalButton = 'apply' | 'once' | 'always' | 'reject';

/** Propuesta que espera a la persona (ajuste sensible, servidor MCP, permiso de una herramienta). */
export type ProposalBlock = {
  id: string;
  /** `action`, `setting`, `workflow`, `mcp_add`, `mcp_remove`, `mcp_tool`, `mcp_call` o `mcp_skill`. */
  kind: string;
  title: string;
  rows: ProposalRow[];
  /** Aviso de riesgo; vacío si no hay. */
  warning: string;
  /** Nombres de variables secretas cuyo valor escribe la persona en la tarjeta. */
  secrets: string[];
  /** No nulo: la tarjeta ofrece la casilla «dejar que el agente use este servidor», con ese valor inicial. */
  assign: boolean | null;
  buttons: ProposalButton[];
};

/** Cambio de un ajuste ya aplicado. `id` identifica el cambio para deshacerlo. */
export type ChangeBlock = { id: string; title: string; from: string; to: string };

/** Lo que la persona decidió, para que el agente lo lea en el próximo mensaje. */
export type Resolution = {
  proposal: string;
  decision: ProposalButton;
  ok: boolean;
  text: string;
  /** La persona detuvo lo aprobado antes de que terminara: ni éxito ni falla. */
  stopped?: boolean;
};

const isText = (value: unknown): value is string => typeof value === 'string';
const BUTTONS: readonly string[] = ['apply', 'once', 'always', 'reject'];

/** Valida (y completa los campos opcionales de) un bloque de propuesta; `undefined` si no tiene la forma. */
export function asProposal(value: unknown): ProposalBlock | undefined {
  const block = value as Partial<ProposalBlock> | null;
  if (!block || !isText(block.id) || !isText(block.kind) || !isText(block.title)) return undefined;
  if (!Array.isArray(block.rows) || !block.rows.every((r) => isText(r?.label) && isText(r.value))) return undefined;
  const buttons = (Array.isArray(block.buttons) ? block.buttons : []).filter((b): b is ProposalButton => BUTTONS.includes(b));
  if (buttons.length === 0) return undefined;
  return {
    id: block.id,
    kind: block.kind,
    title: block.title,
    rows: block.rows,
    warning: isText(block.warning) ? block.warning : '',
    secrets: Array.isArray(block.secrets) ? block.secrets.filter(isText) : [],
    assign: typeof block.assign === 'boolean' ? block.assign : null,
    buttons,
  };
}

/** Valida un bloque de cambio aplicado. */
export function asChange(value: unknown): ChangeBlock | undefined {
  const block = value as Partial<ChangeBlock> | null;
  return block && isText(block.id) && isText(block.title) && isText(block.from) && isText(block.to)
    ? { id: block.id, title: block.title, from: block.from, to: block.to }
    : undefined;
}

/** Archivos que el agente cambió en una respuesta; `more` son los que no entraron en la lista. */
export type FilesBlock = {
  id: string;
  command: boolean;
  files: FileChangeView[];
  more: number;
};

/** Valida un bloque de archivos cambiados. */
export function asFiles(value: unknown): FilesBlock | undefined {
  const block = value as Partial<FilesBlock> | null;
  if (!block || !isText(block.id) || !Array.isArray(block.files)) return undefined;
  if (!block.files.every((file) => isText(file?.path) && ['created', 'modified', 'deleted'].includes(file.change))) return undefined;
  return { id: block.id, command: block.command === true, files: block.files, more: Number(block.more) || 0 };
}

/** Valida un bloque de resolución. */
export function asResolution(value: unknown): Resolution | undefined {
  const block = value as Partial<Resolution> | null;
  return block && isText(block.proposal) && isText(block.text) && typeof block.ok === 'boolean'
    && isText(block.decision) && BUTTONS.includes(block.decision)
    ? { proposal: block.proposal, decision: block.decision as ProposalButton, ok: block.ok, text: block.text,
        ...(block.stopped === true ? { stopped: true } : {}) }
    : undefined;
}

/**
 * Contenido del mensaje de la persona con su decisión. Las comillas invertidas se escapan como
 * secuencia Unicode de JSON (barra invertida, u0060) para que el texto de una herramienta no
 * pueda cerrar el bloque antes de tiempo.
 */
export function resolutionMessage(resolution: Resolution): string {
  return '```boetos-resolution\n' + JSON.stringify(resolution).replace(/`/g, '\\u0060') + '\n```';
}

/** Estado de una propuesta según los mensajes de la conversación. */
export type ProposalStatus =
  | { status: 'pending' }
  | { status: 'resolved'; resolution: Resolution };

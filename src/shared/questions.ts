/**
 * Bloques del agente a la persona dentro de un mensaje: preguntas (acción `ask_user`) y,
 * ver proposals.ts, propuestas, cambios y resoluciones.
 *
 * El host guarda las preguntas normalizadas dentro del mensaje del asistente, en un bloque
 * cercado ```` ```boetos-questions ```` con un JSON de una línea; el panel responde con un
 * mensaje de la persona que lleva un bloque ```` ```boetos-answers ````. Los dos viajan como
 * texto del mensaje (sin migración) y el modelo los lee del historial. Formato del lado del
 * host: `crates/boetos-tasks/src/orchestration.rs` (`QuestionBlock`).
 */

import { parseWidget, widgetText, type Widget } from './widgets';
import {
  asChange, asFiles, asProposal, asResolution,
  type ChangeBlock, type FilesBlock, type ProposalBlock, type ProposalStatus, type Resolution,
} from './proposals';

/** Opción de una pregunta. La última es siempre la de texto libre (`free`), con `label` vacío. */
export type QuestionOption = { id: string; label: string; description: string; free: boolean };
/** Pregunta normalizada por el host; `multiple` permite elegir varias opciones. */
export type Question = { id: string; header: string; question: string; description: string; multiple: boolean; options: QuestionOption[] };
/** Bloque de 1 a 6 preguntas; `id` lo cita la respuesta. */
export type QuestionBlock = { id: string; questions: Question[] };

/** Respuesta a una pregunta: textos elegidos (sin la opción libre) y el texto libre, si lo hay. */
export type Answer = { id: string; header: string; question: string; selected: string[]; other: string };
/** Respuestas de un bloque, enviadas todas juntas. */
export type AnswerBlock = { block: string; answers: Answer[] };

/** Elección en curso de una pregunta: ids de opciones marcadas y texto libre escrito. */
export type Pick = { ids: string[]; other: string };

/** Exact source excerpt attached by the host to an answer. */
export type ChatMemorySource = {
  conversation_id: string;
  message_id: string;
  title: string;
  created_at: string | null;
  external: boolean;
  excerpt: string;
};

/** Tramo de un mensaje que no es texto común. */
export type BlockSegment =
  | { kind: 'questions'; block: QuestionBlock }
  | { kind: 'answers'; answers: AnswerBlock }
  | { kind: 'proposal'; block: ProposalBlock }
  | { kind: 'change'; block: ChangeBlock }
  | { kind: 'files'; block: FilesBlock }
  | { kind: 'resolution'; resolution: Resolution }
  | { kind: 'capture'; reason: string }
  | { kind: 'briefing'; cards: BriefingCard[]; tokens: number }
  | { kind: 'lesson'; lesson: Lesson }
  | { kind: 'widget'; widget: Widget | null; source: string }
  | { kind: 'chat-memory'; sources: ChatMemorySource[] }
  | { kind: 'sources'; urls: string[] };

const FENCE = /```boetos-(questions|answers|proposal|change|files|resolution|capture|sources|chat-memory|briefing|lesson|widget)\n([\s\S]*?)\n?```/g;
export const FREE_OPTION_ID = 'other';

/** Lo que se aprendió de un chat, como lo escribe el host (`lessons.rs`). */
export type Lesson = { skill: string; name: string; instructions: string; previous: number | null; pending: boolean };

/** Una tarjeta del resumen de la mañana, como la escribe el host (`briefing.rs`). */
export type BriefingCard = { title: string; body: string; topic: string; origin: string; chat?: string };

const isText = (value: unknown): value is string => typeof value === 'string';

function isQuestionBlock(value: unknown): value is QuestionBlock {
  const block = value as QuestionBlock;
  return !!block && isText(block.id) && Array.isArray(block.questions) && block.questions.length > 0
    && block.questions.every((q) => isText(q?.id) && isText(q.question) && Array.isArray(q.options)
      && q.options.length > 0 && q.options.every((o) => isText(o?.id) && isText(o.label)));
}

function isAnswerBlock(value: unknown): value is AnswerBlock {
  const block = value as AnswerBlock;
  return !!block && isText(block.block) && Array.isArray(block.answers)
    && block.answers.every((a) => isText(a?.id) && Array.isArray(a.selected) && isText(a.other));
}

function parse(kind: string, json: string): BlockSegment | undefined {
  // Lo escribe el agente: si no se entiende, se muestra con un aviso y su texto.
  if (kind === 'widget') return { kind: 'widget', widget: parseWidget(json), source: json };
  try {
    const value: unknown = JSON.parse(json);
    if (kind === 'questions' && isQuestionBlock(value)) {
      return {
        kind: 'questions', block: {
          id: value.id,
          questions: value.questions.map((q) => ({
            ...q, header: q.header ?? '', description: q.description ?? '', multiple: !!q.multiple,
            options: ensureFree(q.options.map((o) => ({ ...o, description: o.description ?? '', free: !!o.free }))),
          })),
        },
      };
    }
    if (kind === 'lesson') {
      const lesson = value as Lesson | null;
      if (lesson && isText(lesson.skill) && isText(lesson.name) && isText(lesson.instructions)
          && (lesson.previous === null || typeof lesson.previous === 'number') && typeof lesson.pending === 'boolean') {
        return { kind: 'lesson', lesson };
      }
    }
    if (kind === 'briefing') {
      const { cards, tokens } = (value ?? {}) as { cards?: BriefingCard[]; tokens?: unknown };
      if (Array.isArray(cards) && cards.length > 0 && cards.length <= 5 && typeof tokens === 'number'
          && cards.every((card) => isText(card?.title) && isText(card.body) && isText(card.topic) && isText(card.origin)
            && (card.chat === undefined || isText(card.chat)))) {
        return { kind: 'briefing', cards, tokens };
      }
    }
    if (kind === 'capture') {
      const reason = (value as { reason?: unknown } | null)?.reason;
      if (isText(reason)) return { kind: 'capture', reason };
    }
    if (kind === 'sources' && Array.isArray(value) && value.length > 0 && value.length <= 4
        && value.every((url) => isText(url) && /^https?:\/\/\S+$/.test(url))) {
      return { kind: 'sources', urls: value };
    }
    if (kind === 'chat-memory' && Array.isArray(value) && value.length > 0 && value.length <= 4
        && value.every((item) => isText(item?.conversation_id) && isText(item.message_id)
          && isText(item.title) && isText(item.excerpt) && typeof item.external === 'boolean'
          && (item.created_at === null || isText(item.created_at)))) {
      return { kind: 'chat-memory', sources: value };
    }
    if (kind === 'answers' && isAnswerBlock(value)) return { kind: 'answers', answers: value };
    if (kind === 'proposal') {
      const block = asProposal(value);
      if (block) return { kind: 'proposal', block };
    }
    if (kind === 'change') {
      const block = asChange(value);
      if (block) return { kind: 'change', block };
    }
    if (kind === 'files') {
      const block = asFiles(value);
      if (block) return { kind: 'files', block };
    }
    if (kind === 'resolution') {
      const resolution = asResolution(value);
      if (resolution) return { kind: 'resolution', resolution };
    }
  } catch {
    /* un bloque ilegible se deja como texto */
  }
  return undefined;
}

/** Garantiza la regla del formato: exactamente una opción libre y al final. */
function ensureFree(options: QuestionOption[]): QuestionOption[] {
  const fixed = options.filter((option) => !option.free);
  return [...fixed, { id: FREE_OPTION_ID, label: '', description: '', free: true }];
}

/**
 * Separa los bloques de preguntas y respuestas del resto del mensaje, en orden.
 * Los tramos de texto quedan como `string` (siguen siendo Markdown con notas de herramientas);
 * un bloque con JSON inválido se deja como texto.
 */
export function splitBlocks(content: string): (string | BlockSegment)[] {
  const out: (string | BlockSegment)[] = [];
  let last = 0;
  for (const match of content.matchAll(FENCE)) {
    const segment = parse(match[1], match[2].trim());
    if (!segment) continue;
    if (match.index > last) out.push(content.slice(last, match.index));
    out.push(segment);
    last = match.index + match[0].length;
  }
  if (last < content.length) out.push(content.slice(last));
  return out;
}

/** Imagen adjunta a un mensaje de la persona. */
export type ImageRef = { id: string; mime: string };

/**
 * El texto de un mensaje sin su bloque de imágenes, y las que nombra. Como en el host
 * (`chat_images.rs`), solo cuenta un bloque que cierra el mensaje.
 */
export function splitImages(content: string): { text: string; images: ImageRef[] } {
  const match = /```boetos-images\n(.*)\n```\s*$/.exec(content);
  if (match) {
    try {
      const images = (JSON.parse(match[1]) as { images?: ImageRef[] }).images;
      if (Array.isArray(images) && images.every((image) => isText(image?.id) && isText(image.mime))) {
        return { text: content.slice(0, match.index).trimEnd(), images };
      }
    } catch {
      /* un bloque ilegible se deja como texto */
    }
  }
  return { text: content, images: [] };
}

/** Primer bloque de preguntas de un mensaje, si lo tiene. */
export function questionsOf(content: string): QuestionBlock | undefined {
  for (const segment of splitBlocks(content)) if (typeof segment !== 'string' && segment.kind === 'questions') return segment.block;
  return undefined;
}

/** Decisión sobre una propuesta que lleva un mensaje de la persona, si la tiene. */
export function resolutionOf(content: string): Resolution | undefined {
  for (const segment of splitBlocks(content)) if (typeof segment !== 'string' && segment.kind === 'resolution') return segment.resolution;
  return undefined;
}

/** Propuestas de un mensaje del asistente, en orden. */
export function proposalsOf(content: string): ProposalBlock[] {
  return splitBlocks(content).flatMap((segment) => (typeof segment !== 'string' && segment.kind === 'proposal' ? [segment.block] : []));
}

/** Respuestas que lleva un mensaje de la persona, si las tiene. */
export function answersOf(content: string): AnswerBlock | undefined {
  for (const segment of splitBlocks(content)) if (typeof segment !== 'string' && segment.kind === 'answers') return segment.answers;
  return undefined;
}

/**
 * Texto para leer en voz alta o resumir: cambia cada bloque por sus preguntas en prosa
 * (las preguntas) o por una lista corta (las respuestas), sin JSON. `includeSources`
 * conserva las direcciones para copiar o exportar, no para la voz.
 */
export function blocksAsText(content: string, includeSources = false): string {
  const { text, images } = splitImages(content);
  if (images.length) return [blocksAsText(text, includeSources), `[img × ${images.length}]`].filter(Boolean).join('\n');
  return splitBlocks(content).map((segment) => {
    if (typeof segment === 'string') return segment;
    if (segment.kind === 'questions') return segment.block.questions.map((q) => q.question).join('\n');
    if (segment.kind === 'proposal') return segment.block.title;
    if (segment.kind === 'change') return [segment.block.title, segment.block.to].join(': ');
    if (segment.kind === 'resolution') return segment.resolution.text;
    if (segment.kind === 'capture') return segment.reason;
    if (segment.kind === 'widget') return segment.widget ? widgetText(segment.widget) : segment.source;
    if (segment.kind === 'lesson') return `${segment.lesson.name}. ${segment.lesson.instructions}`;
    if (segment.kind === 'briefing') return segment.cards.map((card) => `${card.title}. ${card.body} (${card.origin})`).join('\n');
    if (segment.kind === 'files') return segment.block.files.map((file) => file.path).join('\n');
    if (segment.kind === 'sources') return includeSources ? segment.urls.map((url) => `- ${url}`).join('\n') : '';
    if (segment.kind === 'chat-memory') return includeSources ? segment.sources.map((source) => {
      const title = source.title.replace(/\s+/g, ' ').replace(/[\\`*_{}\[\]()#+.!|<>~]/g, '\\$&');
      return `- ${title}${source.created_at ? ` (${source.created_at.slice(0, 10)})` : ''}`;
    }).join('\n') : '';
    return segment.answers.answers.map((a) => [...a.selected, a.other].filter(Boolean).join(', ')).join('\n');
  }).join('\n');
}

/** `true` si la elección cumple: al menos una opción, y si la libre está marcada, con texto. */
export function isAnswered(pick: Pick | undefined): boolean {
  if (!pick || pick.ids.length === 0) return false;
  return !pick.ids.includes(FREE_OPTION_ID) || pick.other.trim().length > 0;
}

/** Arma las respuestas a partir de lo elegido, con los textos (no los ids) para que el modelo las entienda. */
export function buildAnswers(block: QuestionBlock, picks: Record<string, Pick>): AnswerBlock {
  return {
    block: block.id,
    answers: block.questions.map((q) => {
      const pick = picks[q.id] ?? { ids: [], other: '' };
      return {
        id: q.id, header: q.header, question: q.question,
        selected: q.options.filter((o) => !o.free && pick.ids.includes(o.id)).map((o) => o.label),
        other: pick.ids.includes(FREE_OPTION_ID) ? pick.other.trim() : '',
      };
    }),
  };
}

/**
 * Contenido del mensaje de respuesta. Las comillas invertidas se escapan como secuencia Unicode de JSON (barra invertida, u0060) para que
 * un texto libre no pueda cerrar el bloque antes de tiempo.
 */
export function answersMessage(answers: AnswerBlock): string {
  return '```boetos-answers\n' + JSON.stringify(answers).replace(/`/g, '\\u0060') + '\n```';
}

/** Estado de un bloque según los mensajes que lo siguen. */
export type BlockStatus =
  | { status: 'pending' }
  | { status: 'answered'; answers: AnswerBlock }
  | { status: 'dismissed' };

/**
 * Estado de cada propuesta de una conversación: resuelta si un mensaje de la persona lleva su
 * decisión, pendiente si no. Escribir otra cosa no la descarta, y la decisión puede haber quedado
 * antes que la respuesta que la mostró (se decide también mientras el agente escribe).
 */
export function proposalStatuses(messages: { role: string; content: string }[]): Map<string, ProposalStatus> {
  const decided = new Map(messages.filter((message) => message.role === 'user')
    .flatMap((message) => resolutionOf(message.content) ?? []).map((resolution) => [resolution.proposal, resolution]));
  const statuses = new Map<string, ProposalStatus>();
  for (const message of messages) {
    if (message.role !== 'assistant') continue;
    for (const { id } of proposalsOf(message.content)) {
      const resolution = decided.get(id);
      statuses.set(id, resolution ? { status: 'resolved', resolution } : { status: 'pending' });
    }
  }
  return statuses;
}

/**
 * Si tras decidir `proposal` el agente ya puede seguir: el mensaje que la mostró no tiene otra
 * tarjeta ni pregunta pendiente. Falso si ese mensaje no quedó guardado (respuesta cancelada).
 */
export function readyToContinue(messages: { role: string; content: string }[], proposal: string): boolean {
  const source = messages.find((message) => message.role === 'assistant' && proposalsOf(message.content).some((block) => block.id === proposal));
  if (!source) return false;
  const statuses = proposalStatuses(messages);
  const question = questionsOf(source.content);
  return proposalsOf(source.content).every((block) => statuses.get(block.id)?.status === 'resolved')
    && (!question || blockStatuses(messages).get(question.id)?.status !== 'pending');
}

/**
 * Estado de cada bloque de preguntas de una conversación: respondido si un mensaje posterior de
 * la persona lo cita, descartado si la persona escribió otra cosa después, pendiente si no.
 * `messages` va en orden; devuelve un mapa por id de bloque.
 */
export function blockStatuses(messages: { role: string; content: string }[]): Map<string, BlockStatus> {
  const statuses = new Map<string, BlockStatus>();
  messages.forEach((message, index) => {
    if (message.role !== 'assistant') return;
    const block = questionsOf(message.content);
    if (!block) return;
    let status: BlockStatus = { status: 'pending' };
    for (const later of messages.slice(index + 1)) {
      // Decidir una tarjeta no es cambiar de tema: la pregunta sigue abierta.
      if (later.role !== 'user' || resolutionOf(later.content)) continue;
      const answers = answersOf(later.content);
      status = answers?.block === block.id ? { status: 'answered', answers } : { status: 'dismissed' };
      break;
    }
    statuses.set(block.id, status);
  });
  return statuses;
}

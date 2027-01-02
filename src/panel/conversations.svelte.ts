import type { ApprovalLevel, Conversation, Message } from '../shared/ipc.generated';
import { resolutionMessage, type Resolution } from '../shared/proposals';
import { readyToContinue } from '../shared/questions';
import { t } from '../shared/i18n.svelte';
import { errorCode } from './task-api';
import type { ConversationApi } from './conversation-api';
import { conversationMarkdown } from './conversation-markdown';

const MAX_CONTENT_BYTES = 64 * 1024;
const TITLE_FROM_MESSAGE = 48;
/** Clave de los errores que no son de un chat en particular (la lista, crear uno). */
const GENERAL = '';

/** Una respuesta que terminó: su mensaje o el código de por qué falló. */
export interface Finished { conversationId: string; message?: Message; error?: string }

/** Una fila del chat: un mensaje guardado o, sin `message`, la respuesta que se está escribiendo. */
export interface Row { key: string; message?: Message; version?: { index: number; ids: string[] } }

/** Mensajes que se dibujan al abrir un chat. */
export const PAGE = 30;
/** Máximo de mensajes anteriores que se suman por vez, para que entren en un cuadro sin trabar. */
export const STEP = 5;

/**
 * Conversaciones del panel: el oyente de `conversation_message` se registra antes de pedir
 * la lista y los mensajes; lo que llegue mientras cargan se incorpora sin duplicar (por id).
 * Cada respuesta, borrador y error es de su chat: se puede pasar a otro y escribir ahí mientras
 * uno responde.
 */
export class ConversationSync {
  items = $state<Conversation[]>([]);
  messages = $state<Message[]>([]);
  selected = $state<string>();
  ready = $state(false);
  sending = $state(false);
  /** Se están pidiendo los mensajes del chat elegido. */
  loading = $state(false);
  /** No se pudieron pedir: `reload` lo intenta de nuevo. */
  loadFailed = $state(false);
  /** Texto parcial de cada respuesta en curso, por chat; se descarta al llegar el mensaje final. */
  drafts = $state<Record<string, string>>({});
  /** Chats con una respuesta que la persona todavía no vio. */
  unread = $state<Record<string, boolean>>({});
  /** La última respuesta que terminó, en cualquier chat. */
  finished = $state<Finished>();
  /** Nivel elegido sin un chat abierto: lo recibe el próximo que se cree. */
  nextApproval = $state<ApprovalLevel>();
  /** Proyecto que va a tener el próximo chat, si se eligió antes de crearlo. */
  nextProject = $state<string | null>(null);
  /** Decisiones ya aplicadas, para que la tarjeta cambie al instante. */
  decided = $state<Record<string, Resolution>>({});

  #api: ConversationApi;
  #closed = false;
  #stops: (() => void)[] = [];
  #errors = $state<Record<string, string>>({});
  #details = $state<Record<string, string>>({});
  /** Mensajes que llegan mientras se carga su chat. */
  #pending: Message[] = [];
  #selection = 0;
  /** Decisiones tomadas durante una respuesta, por chat; se cuentan al agente cuando termina. */
  #waiting = new Map<string, Resolution[]>();
  #replies = 0;
  /** Clave de la fila de cada respuesta en curso, por chat. */
  #liveKeys = new Map<string, string>();
  /** Mensajes que heredaron la fila de su borrador. */
  #rowKeys = new Map<string, string>();
  /** La versión que la persona mira. Sin elección se muestra la más reciente. */
  #versionChoice = $state<Record<string, string>>({});
  #versions = $derived.by(() => {
    const groups = new Map<string, Message[]>();
    for (const message of this.messages) {
      if (!message.reply_to) continue;
      const versions = groups.get(message.reply_to) ?? [];
      versions.push(message);
      groups.set(message.reply_to, versions);
    }
    return groups;
  });

  constructor(api: ConversationApi) {
    this.#api = api;
  }

  /** El chat elegido tiene una respuesta en curso. */
  get replying(): boolean {
    return this.#replying;
  }

  // Derivado: llegan muchos fragmentos por segundo y ninguno cambia esto ni las filas.
  #replying = $derived.by(() => this.isReplying(this.selected));

  isReplying(conversationId: string | undefined): boolean {
    return conversationId !== undefined && this.drafts[conversationId] !== undefined;
  }

  /**
   * Cuántos mensajes viejos del chat elegido no se dibujan todavía. Dibujar cientos de golpe
   * congela el panel; `messages` los tiene todos y quedan a un `showEarlier` de distancia.
   */
  earlier = $state(0);
  /** Fin exclusivo de la ventana alrededor de una coincidencia; sin fin, sigue lo último. */
  #end = $state<number>();

  /** Los mensajes que se dibujan: los últimos, y los anteriores que ya se pidieron ver. */
  get shown(): Message[] {
    return this.earlier || this.#end !== undefined ? this.messages.slice(this.earlier, this.#end) : this.messages;
  }

  /** Cuántos mensajes posteriores quedan fuera de una ventana abierta desde la búsqueda. */
  get later(): number {
    return this.#end === undefined ? 0 : this.messages.length - this.#end;
  }

  /**
   * Lo que se dibuja, con la respuesta en curso al final. Al terminar, el mensaje conserva la
   * clave de su borrador: lo ya dibujado queda y no se arma de nuevo toda la respuesta.
   */
  rows: Row[] = $derived.by(() => {
    const rows: Row[] = [];
    const shownGroups = new Set<string>();
    for (let message of this.shown) {
      let rowId = message.id;
      const question = message.reply_to;
      let version: Row['version'];
      if (question) {
        if (shownGroups.has(question)) continue;
        shownGroups.add(question);
        const versions = this.#versions.get(question)!;
        const chosen = versions.findIndex((item) => item.id === this.#versionChoice[question]);
        const index = chosen < 0 ? versions.length - 1 : chosen;
        rowId = versions[versions.length - 1].id;
        message = versions[index];
        if (versions.length > 1) version = { index, ids: versions.map((item) => item.id) };
      }
      rows.push({ key: this.#rowKeys.get(rowId) ?? rowId, message, version });
    }
    if (this.replying && !this.later) rows.push({ key: this.#liveKeys.get(this.selected!) ?? 'draft' });
    return rows;
  });

  /** Suma a la vista los `count` mensajes anteriores. */
  showEarlier(count = STEP) {
    this.earlier = Math.max(0, this.earlier - count);
  }

  /** Centra una página acotada en el mensaje guardado; `false` si ya no está. */
  showMatch(messageId: string): boolean {
    const at = this.messages.findIndex((message) => message.id === messageId);
    if (at < 0) return false;
    this.showVersion(messageId);
    this.earlier = Math.max(0, Math.min(at - Math.floor(PAGE / 2), this.messages.length - PAGE));
    const end = this.earlier + PAGE;
    this.#end = end < this.messages.length ? end : undefined;
    return true;
  }

  /** Cambia solo la versión visible de su pregunta; el historial guardado sigue intacto. */
  showVersion(messageId: string): void {
    const question = this.messages.find((message) => message.id === messageId)?.reply_to;
    if (question) this.#versionChoice[question] = messageId;
  }

  /** Última versión de la última pregunta, o la pregunta si el intento no llegó a guardarse. */
  get repeatable(): Message | undefined {
    if (this.loading || this.loadFailed || !this.#api.reply) return;
    for (let at = this.messages.length - 1; at >= 0; at--) {
      const message = this.messages[at];
      if (message.role === 'user') return this.#versions.get(message.id)?.at(-1) ?? message;
    }
  }

  /** Repite solo si el chat y la versión siguen vigentes. `true` pide confirmar el aviso. */
  async repeat(previous: Message, confirmEffects = false): Promise<boolean> {
    if (this.replying || this.sending || previous.conversation_id !== this.selected || this.repeatable?.id !== previous.id) return false;
    this.showLatest();
    return this.#reply(previous.conversation_id, previous.id, confirmEffects);
  }

  /** Suma como máximo una página posterior. Al llegar al final, sigue los mensajes nuevos. */
  showLater(): void {
    if (this.#end === undefined) return;
    this.#end = this.later > PAGE ? this.#end + PAGE : undefined;
  }

  /** Desde una coincidencia vieja, vuelve a los mensajes recientes sin dibujar todo el chat. */
  showLatest(): void {
    if (this.#end === undefined) return;
    this.#end = undefined;
    this.earlier = Math.max(0, this.messages.length - PAGE);
  }

  /** Borrador de la respuesta en curso del chat elegido. */
  get draft(): string {
    return this.drafts[this.selected ?? GENERAL] ?? '';
  }

  /** Error del chat elegido o, si no hay, el general. */
  get error(): string | undefined {
    return this.#errors[this.selected ?? GENERAL] ?? this.#errors[GENERAL];
  }

  /** Motivo técnico del error de la última respuesta del chat elegido, si es ese el que se muestra. */
  get errorDetail(): string | undefined {
    const id = this.selected ?? GENERAL;
    return this.#errors[id] ? this.#details[id] : undefined;
  }

  /** Anota o borra (sin `code`) el error de un chat. */
  #fail(conversationId: string | undefined, code?: string) {
    const { [conversationId ?? GENERAL]: _gone, ...rest } = this.#errors;
    delete this.#details[conversationId ?? GENERAL];
    this.#errors = code ? { ...rest, [conversationId ?? GENERAL]: code } : rest;
  }

  async start() {
    try {
      this.#stops.push(await this.#api.watchMessages((message) => this.#announced(message)));
      if (this.#closed) return;
      this.items = await this.#api.list();
      this.ready = true;
      this.#fail(undefined);
      if (this.items.length) await this.select(this.items[0].id);
    } catch {
      this.#fail(undefined, 'storage');
    }
  }

  /** Vuelve a pedir la lista (un agente abrió un chat nuevo); la selección actual no cambia. */
  async refresh() {
    try {
      this.items = await this.#api.list();
    } catch {
      /* la lista anterior sigue siendo válida */
    }
  }

  stop() {
    this.#closed = true;
    this.#stops.forEach((stop) => stop());
    this.#stops = [];
  }

  /** Abre el chat y conserva solo la carga más reciente, aunque se vuelva al mismo chat. */
  async select(conversationId: string) {
    if (this.selected === conversationId && !this.loadFailed && !this.loading) return;
    const selection = ++this.#selection;
    this.selected = conversationId;
    const { [conversationId]: _seen, ...unread } = this.unread;
    this.unread = unread;
    // Nunca quedan a la vista los mensajes de otro chat.
    this.messages = [];
    this.earlier = 0;
    this.#end = undefined;
    this.#pending = [];
    this.loading = true;
    this.loadFailed = false;
    const current = () => !this.#closed && this.#selection === selection;
    try {
      const loaded = await this.#api.messages(conversationId);
      if (!current()) return;
      const seen = new Set(loaded.map((message) => message.id));
      this.messages = [...loaded, ...this.#pending.filter((message) => !seen.has(message.id))]
        .sort((a, b) => a.ordinal - b.ordinal);
      this.earlier = Math.max(0, this.messages.length - PAGE);
    } catch (failure) {
      if (!current()) return;
      if (errorCode(failure) === 'not_found') {
        this.#clear();
        this.items = this.items.filter((item) => item.id !== conversationId);
      } else this.loadFailed = true;
    } finally {
      if (current()) {
        this.loading = false;
        this.#pending = [];
      }
    }
  }

  /** Vuelve a pedir los mensajes del chat elegido tras una carga fallida. */
  async reload() {
    if (this.selected && this.loadFailed) await this.select(this.selected);
  }

  /** Abre un chat en blanco: se crea al enviar el primer mensaje, que le da el título. */
  startNew() {
    this.#clear();
    this.nextApproval = undefined;
    this.nextProject = null;
    this.#fail(undefined);
  }

  /** Deja la vista sin ningún chat elegido. */
  #clear() {
    this.#selection++;
    this.selected = undefined;
    this.messages = [];
    this.earlier = 0;
    this.#end = undefined;
    this.#pending = [];
    this.loading = false;
    this.loadFailed = false;
  }

  /** Crea una conversación; sin título usa uno derivado del primer mensaje. */
  async create(title?: string): Promise<Conversation | undefined> {
    try {
      let created = await this.#api.create(title?.trim() || t('conv.untitled'));
      if (this.nextApproval && this.nextApproval !== created.approval) {
        created = await this.#api.approve(created.id, this.nextApproval);
      }
      if (this.nextProject) created = await this.#api.setProject(created.id, this.nextProject);
      this.nextApproval = undefined;
      this.nextProject = null;
      const firstUnpinned = this.items.findIndex((item) => !item.pinned);
      const at = firstUnpinned < 0 ? this.items.length : firstUnpinned;
      this.items = [...this.items.slice(0, at), created, ...this.items.slice(at)];
      this.#clear();
      this.selected = created.id;
      this.#fail(undefined);
      return created;
    } catch (failure) {
      this.#fail(undefined, errorCode(failure) ?? 'storage');
      return undefined;
    }
  }

  /** Nivel de aprobación del chat elegido o, sin uno, el que va a tener el próximo si ya se eligió. */
  get approval(): ApprovalLevel | undefined {
    return this.items.find((item) => item.id === this.selected)?.approval ?? this.nextApproval;
  }

  /** Cambia el nivel del chat elegido; sin chat, lo recuerda para el próximo. */
  async setApproval(level: ApprovalLevel): Promise<void> {
    const conversationId = this.selected;
    if (!conversationId) {
      this.nextApproval = level;
      return;
    }
    try {
      const updated = await this.#api.approve(conversationId, level);
      this.items = this.items.map((item) => item.id === conversationId ? updated : item);
      this.#fail(conversationId);
    } catch (failure) {
      this.#fail(conversationId, errorCode(failure) ?? 'storage');
      // Vuelve a dibujar el selector con el nivel que de verdad rige.
      this.items = [...this.items];
    }
  }

  /** Proyecto del chat elegido o, sin uno, el que va a tener el próximo. */
  get project(): string | null {
    return this.selected ? (this.items.find((item) => item.id === this.selected)?.project_id ?? null) : this.nextProject;
  }

  /** Cambia el proyecto del chat elegido; sin chat, lo recuerda para el próximo. */
  async setProject(projectId: string | null): Promise<void> {
    const conversationId = this.selected;
    if (!conversationId) {
      this.nextProject = projectId;
      return;
    }
    try {
      const updated = await this.#api.setProject(conversationId, projectId);
      this.items = this.items.map((item) => item.id === conversationId ? updated : item);
      this.#fail(conversationId);
    } catch (failure) {
      this.#fail(conversationId, errorCode(failure) ?? 'storage');
      this.items = [...this.items];
    }
  }

  /**
   * Cuenta al agente una decisión ya aplicada. Se puede decidir mientras responde: espera a que
   * termine. El agente sigue solo cuando no queda otra tarjeta pendiente en ese mensaje.
   */
  async resolve(conversationId: string, resolution: Resolution): Promise<void> {
    this.decided = { ...this.decided, [resolution.proposal]: resolution };
    this.#waiting.set(conversationId, [...this.#waiting.get(conversationId) ?? [], resolution]);
    if (!this.isReplying(conversationId)) await this.#settle(conversationId);
  }

  /** Guarda decisiones pendientes; tras detener la respuesta no arranca otra por su cuenta. */
  async #settle(conversationId: string, continueAfter = true) {
    const waiting = this.#waiting.get(conversationId) ?? [];
    this.#waiting.delete(conversationId);
    let next = false;
    for (const resolution of waiting) {
      try {
        this.#receive(await this.#api.append(conversationId, resolutionMessage(resolution)));
        const ready = readyToContinue(await this.#api.messages(conversationId), resolution.proposal);
        // Lo que la persona detuvo no hace seguir al agente.
        next = (ready && !resolution.stopped) || next;
      } catch (failure) {
        this.#fail(conversationId, errorCode(failure) ?? 'storage');
      }
    }
    if (next && continueAfter) void this.#reply(conversationId);
  }

  /** Fija o desfija una conversación y reordena el listado: las fijadas van arriba. Devuelve el código de error, si falló. */
  async pin(conversationId: string, pinned: boolean): Promise<string | undefined> {
    try {
      const updated = await this.#api.pin(conversationId, pinned);
      const items = this.items.map((item) => item.id === conversationId ? updated : item);
      // Fijadas primero; dentro de cada grupo, la más nueva arriba (igual que el host).
      this.items = [...items].sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned)
        || b.created_at.localeCompare(a.created_at) || b.id.localeCompare(a.id));
      return undefined;
    } catch (failure) {
      return errorCode(failure) ?? 'storage';
    }
  }

  /** Valida y guarda el título; conserva selección y orden. Devuelve un código si falla. */
  async rename(conversationId: string, title: string): Promise<string | undefined> {
    const trimmed = title.trim();
    if (!trimmed || [...trimmed].length > 200) return 'invalid_input';
    try {
      const updated = await this.#api.rename(conversationId, trimmed);
      this.items = this.items.map((item) => item.id === conversationId ? { ...item, title: updated.title } : item);
      return undefined;
    } catch (failure) {
      return errorCode(failure) ?? 'storage';
    }
  }

  /** Lee todos los mensajes guardados, incluidos los que la vista no dibuja, y abre el guardado. */
  async exportMarkdown(conversation: Conversation): Promise<boolean> {
    const messages = await this.#api.messages(conversation.id);
    const markdown = conversationMarkdown(conversation, messages, {
      user: t('conv.exportUser'),
      assistant: t('conv.assistant'),
      created: t('conv.exportCreated'),
      unknownDate: t('conv.exportUnknownDate'),
      stopped: t('conv.stopped'),
      failed: t('conv.failed'),
    });
    return this.#api.saveMarkdown(markdown, t('conv.export'));
  }

  /** Propaga los errores del host; `offset` y `limit` cuentan coincidencias. */
  search(query: string, offset: number, limit: number) {
    return this.#api.search(query, offset, limit);
  }

  /** Mensaje de usuario; crea la conversación si no hay ninguna elegida. Devuelve `false` si falló. */
  async send(content: string, images: string[] = [], untitled = ''): Promise<boolean> {
    const text = content.trim();
    if ((!text && !images.length) || this.sending) return false;
    let conversationId = this.selected;
    if (new TextEncoder().encode(text).length > MAX_CONTENT_BYTES) {
      this.#fail(conversationId, 'message_too_long');
      return false;
    }
    // Sin la conversación a la vista no se escribe en ella: primero se intenta abrirla de nuevo.
    await this.reload();
    if (this.loadFailed || this.selected !== conversationId) return false;
    this.sending = true;
    this.showLatest();
    this.#fail(conversationId);
    this.#fail(undefined);
    try {
      if (!conversationId) conversationId = (await this.create(text.slice(0, TITLE_FROM_MESSAGE) || untitled))?.id;
      if (!conversationId) return false;
      this.#receive(await this.#api.append(conversationId, text, images));
      void this.#reply(conversationId);
      return true;
    } catch (failure) {
      this.#fail(conversationId, errorCode(failure) ?? 'storage');
      return false;
    } finally {
      this.sending = false;
    }
  }

  /** Detiene la respuesta en curso de un chat (el elegido si no se indica), si la hay. */
  cancelReply(conversationId = this.selected): void {
    if (this.isReplying(conversationId)) void this.#api.cancelReply?.(conversationId!).catch(() => {});
  }

  /** Sustituye el borrador por el mensaje guardado. `true` significa que el host
   * exige un aviso antes de repetir; en ese caso todavía no empezó otro intento. */
  async #reply(conversationId: string, previousId?: string, confirmEffects = false): Promise<boolean> {
    if (!this.#api.reply || this.isReplying(conversationId)) return false;
    if (!previousId) this.#fail(conversationId);
    const key = `reply-${++this.#replies}`;
    this.#liveKeys.set(conversationId, key);
    this.drafts = { ...this.drafts, [conversationId]: '' };
    const done: Finished = { conversationId };
    let detail: string | undefined;
    let needsConfirmation = false;
    try {
      done.message = await this.#api.reply(conversationId, (text) => {
        if (this.isReplying(conversationId)) this.drafts[conversationId] += text;
      }, (reason) => {
        // Puede llegar antes o después del rechazo.
        detail = reason;
        if (done.error && this.#errors[conversationId] === done.error) this.#details[conversationId] = reason;
      }, previousId, confirmEffects);
      done.error = done.message.error_code ?? undefined;
      this.#fail(conversationId);
      this.#rowKeys.set(done.message.id, key);
      if (done.message.reply_to) delete this.#versionChoice[done.message.reply_to];
      this.#receive(done.message);
    } catch (failure) {
      done.error = errorCode(failure) ?? 'unavailable';
      needsConfirmation = done.error === 'repeat_confirmation_required';
    } finally {
      // Detenerla o borrar el chat no es una falla.
      if (!needsConfirmation && done.error && done.error !== 'cancelled' && this.items.some((item) => item.id === conversationId)) {
        this.#fail(conversationId, done.error);
        if (detail) this.#details[conversationId] = detail;
      }
      const { [conversationId]: _done, ...rest } = this.drafts;
      this.drafts = rest;
      this.#liveKeys.delete(conversationId);
      if (!needsConfirmation) {
        if (this.selected !== conversationId && done.error !== 'cancelled') this.unread = { ...this.unread, [conversationId]: true };
        this.finished = done;
      }
      void this.#settle(conversationId, !needsConfirmation && done.message?.status !== 'stopped' && done.error !== 'cancelled');
    }
    return needsConfirmation;
  }

  /** Borra la conversación; `deleteTasks` también borra sus tareas. Propaga el código de error. */
  async remove(conversationId: string, deleteTasks: boolean): Promise<string | undefined> {
    this.cancelReply(conversationId);
    try {
      await this.#api.remove(conversationId, deleteTasks);
      this.items = this.items.filter((item) => item.id !== conversationId);
      if (this.selected === conversationId) this.#clear();
      this.#fail(conversationId);
      return undefined;
    } catch (failure) {
      return errorCode(failure) ?? 'storage';
    }
  }

  /** Vincula una tarea a la conversación elegida; falla en silencio (es un extra). */
  attach(taskId: string): void {
    const conversationId = this.selected;
    if (!conversationId) return;
    void this.#api.attach(conversationId, taskId).catch(() => {});
  }

  /** Un mensaje que avisa el host. El de la respuesta en curso ya está a la vista: lo trae `reply`. */
  #announced(message: Message) {
    const draft = this.drafts[message.conversation_id];
    if (message.role === 'assistant' && draft && draft.trim() === message.content.trim()) return;
    // Un chat que el panel no conoce lo abrió un agente o un celular vinculado.
    if (!this.items.some((item) => item.id === message.conversation_id)) void this.refresh();
    if (message.reply_to && !this.messages.some((item) => item.id === message.id)) {
      delete this.#versionChoice[message.reply_to];
    }
    this.#receive(message);
  }

  #receive(message: Message) {
    // Los de otros chats se leen al abrirlos.
    if (message.conversation_id !== this.selected) return;
    if (this.loading) {
      this.#pending.push(message);
      return;
    }
    const rest = this.messages.filter((item) => item.id !== message.id);
    this.messages = [...rest, message].sort((a, b) => a.ordinal - b.ordinal);
  }
}

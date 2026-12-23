import type { ApprovalLevel, Conversation, Message } from '../shared/ipc.generated';
import { resolutionMessage, type Resolution } from '../shared/proposals';
import { readyToContinue } from '../shared/questions';
import { t } from '../shared/i18n.svelte';
import { errorCode } from './task-api';
import type { ConversationApi } from './conversation-api';

const MAX_CONTENT_BYTES = 64 * 1024;
const TITLE_FROM_MESSAGE = 48;

/**
 * Conversaciones del panel: el oyente de `conversation_message` se registra antes de pedir
 * la lista y los mensajes; lo que llegue mientras cargan se incorpora sin duplicar (por id).
 */
export class ConversationSync {
  items = $state<Conversation[]>([]);
  messages = $state<Message[]>([]);
  selected = $state<string>();
  ready = $state(false);
  error = $state<string | undefined>();
  sending = $state(false);
  /** Texto parcial de la respuesta en curso; se descarta al llegar el mensaje final. */
  draft = $state('');
  replying = $state(false);
  /** Nivel elegido sin un chat abierto: lo recibe el próximo que se cree. */
  nextApproval = $state<ApprovalLevel>();
  /** Decisiones ya aplicadas, para que la tarjeta cambie al instante. */
  decided = $state<Record<string, Resolution>>({});

  #api: ConversationApi;
  #closed = false;
  #stops: (() => void)[] = [];
  #loading = false;
  #pending: Message[] = [];
  /** Decisiones tomadas durante una respuesta; se cuentan al agente cuando termina. */
  #waiting: { conversationId: string; resolution: Resolution }[] = [];

  constructor(api: ConversationApi) {
    this.#api = api;
  }

  async start() {
    try {
      this.#stops.push(await this.#api.watchMessages((message) => this.#receive(message)));
      if (this.#closed) return;
      this.items = await this.#api.list();
      this.ready = true;
      this.error = undefined;
      if (this.items.length) await this.select(this.items[0].id);
    } catch {
      this.error = 'storage';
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

  async select(conversationId: string) {
    if (this.selected === conversationId) return;
    this.selected = conversationId;
    this.#loading = true;
    try {
      const loaded = await this.#api.messages(conversationId);
      if (this.#closed || this.selected !== conversationId) return;
      const seen = new Set(loaded.map((message) => message.id));
      this.messages = [...loaded, ...this.#pending.filter((message) => message.conversation_id === conversationId && !seen.has(message.id))]
        .sort((a, b) => a.ordinal - b.ordinal);
      this.#pending = this.#pending.filter((message) => message.conversation_id !== conversationId);
      this.error = undefined;
    } catch (failure) {
      if (errorCode(failure) === 'not_found') {
        this.selected = undefined;
        this.messages = [];
        this.items = this.items.filter((item) => item.id !== conversationId);
      } else this.error = errorCode(failure) ?? 'storage';
    } finally {
      this.#loading = false;
    }
  }

  /** Crea una conversación; sin título usa uno derivado del primer mensaje. */
  async create(title?: string): Promise<Conversation | undefined> {
    try {
      let created = await this.#api.create(title?.trim() || t('conv.untitled'));
      if (this.nextApproval && this.nextApproval !== created.approval) {
        created = await this.#api.approve(created.id, this.nextApproval);
      }
      this.nextApproval = undefined;
      const firstUnpinned = this.items.findIndex((item) => !item.pinned);
      const at = firstUnpinned < 0 ? this.items.length : firstUnpinned;
      this.items = [...this.items.slice(0, at), created, ...this.items.slice(at)];
      this.selected = created.id;
      this.messages = [];
      this.error = undefined;
      return created;
    } catch (failure) {
      this.error = errorCode(failure) ?? 'storage';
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
      this.error = undefined;
    } catch (failure) {
      this.error = errorCode(failure) ?? 'storage';
      // Vuelve a dibujar el selector con el nivel que de verdad rige.
      this.items = [...this.items];
    }
  }

  /**
   * Cuenta al agente una decisión ya aplicada. Se puede decidir mientras responde: espera a que
   * termine. El agente sigue solo cuando no queda otra tarjeta pendiente en ese mensaje.
   */
  async resolve(conversationId: string, resolution: Resolution): Promise<void> {
    this.decided = { ...this.decided, [resolution.proposal]: resolution };
    this.#waiting.push({ conversationId, resolution });
    if (!this.replying) await this.#settle();
  }

  async #settle() {
    let next: string | undefined;
    while (!this.replying && this.#waiting.length) {
      const { conversationId, resolution } = this.#waiting.shift()!;
      try {
        const message = await this.#api.append(conversationId, resolutionMessage(resolution));
        if (this.selected === conversationId) this.#receive(message);
        const messages = this.selected === conversationId ? this.messages : await this.#api.messages(conversationId);
        if (readyToContinue(messages, resolution.proposal)) next = conversationId;
      } catch (failure) {
        this.error = errorCode(failure) ?? 'storage';
      }
    }
    if (next) void this.#reply(next);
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

  /** Mensaje de usuario; crea la conversación si no hay ninguna elegida. Devuelve `false` si falló. */
  async send(content: string): Promise<boolean> {
    const text = content.trim();
    if (!text || text.length > MAX_CONTENT_BYTES || this.sending) return false;
    this.sending = true;
    this.error = undefined;
    try {
      let conversationId = this.selected;
      if (!conversationId) conversationId = (await this.create(text.slice(0, TITLE_FROM_MESSAGE)))?.id;
      if (!conversationId) return false;
      const message = await this.#api.append(conversationId, text);
      if (this.selected === conversationId) this.messages = [...this.messages, message];
      void this.#reply(conversationId);
      return true;
    } catch (failure) {
      this.error = errorCode(failure) ?? 'storage';
      return false;
    } finally {
      this.sending = false;
    }
  }

  /** Detiene la respuesta en curso, si la hay. */
  cancelReply(): void {
    void this.#api.cancelReply?.().catch(() => {});
  }

  /** Pide la respuesta al proveedor; un error deja el mensaje del usuario y se muestra sin texto parcial. */
  async #reply(conversationId: string) {
    if (!this.#api.reply || this.replying) return;
    this.replying = true;
    this.draft = '';
    try {
      const message = await this.#api.reply(conversationId, (text) => {
        if (this.selected === conversationId) this.draft += text;
      });
      if (this.selected === conversationId) this.#receive(message);
    } catch (failure) {
      const code = errorCode(failure);
      if (code !== 'cancelled') this.error = code ?? 'unavailable';
    } finally {
      this.replying = false;
      this.draft = '';
      void this.#settle();
    }
  }

  /** Borra la conversación; `deleteTasks` también borra sus tareas. Propaga el código de error. */
  async remove(conversationId: string, deleteTasks: boolean): Promise<string | undefined> {
    try {
      await this.#api.remove(conversationId, deleteTasks);
      this.items = this.items.filter((item) => item.id !== conversationId);
      if (this.selected === conversationId) {
        this.selected = undefined;
        this.messages = [];
      }
      this.error = undefined;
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

  #receive(message: Message) {
    if (message.conversation_id !== this.selected || this.#loading) {
      this.#pending.push(message);
      return;
    }
    const rest = this.messages.filter((item) => item.id !== message.id);
    this.messages = [...rest, message].sort((a, b) => a.ordinal - b.ordinal);
  }
}

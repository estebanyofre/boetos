import { Channel, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { CONVERSATION_MESSAGE_EVENT, type ApprovalLevel, type ChatFragment, type Conversation, type ConversationMatch, type Message } from '../shared/ipc.generated';

/** Frontera de conversaciones. La implementación nativa llama a Tauri; la demo vive en task-demo.ts. */
export interface ConversationApi {
  list(): Promise<Conversation[]>;
  /** Guarda el título y devuelve el chat actualizado. */
  rename(conversationId: string, title: string): Promise<Conversation>;
  /** Busca una página de coincidencias literales; los resultados de mensaje incluyen su id. */
  search(query: string, offset: number, limit: number): Promise<ConversationMatch[]>;
  /** Guarda el Markdown en el destino que elija la persona; `false` si cancela. */
  saveMarkdown(markdown: string, dialogTitle: string): Promise<boolean>;
  messages(conversationId: string): Promise<Message[]>;
  create(title: string): Promise<Conversation>;
  append(conversationId: string, content: string, images?: string[]): Promise<Message>;
  remove(conversationId: string, deleteTasks: boolean): Promise<void>;
  attach(conversationId: string, taskId: string): Promise<void>;
  /** Fija o desfija una conversación; devuelve la conversación actualizada. */
  pin(conversationId: string, pinned: boolean): Promise<Conversation>;
  /** Cambia cuándo pide permiso el agente en una conversación; devuelve la conversación actualizada. */
  approve(conversationId: string, level: ApprovalLevel): Promise<Conversation>;
  setProject(conversationId: string, projectId: string | null): Promise<Conversation>;
  /** Transmite fragmentos y devuelve el mensaje guardado, incluso incompleto. Con `previousId`
   * repite esa respuesta. El host puede exigir `confirmEffects` para repetir sin acciones.
   * `onDetail` recibe el detalle técnico si está disponible. */
  reply?(conversationId: string, onFragment: (text: string) => void, onDetail: (detail: string) => void, previousId?: string, confirmEffects?: boolean): Promise<Message>;
  /** Cancela la respuesta en curso de ese chat. */
  cancelReply?(conversationId: string): Promise<void>;
  /** Resuelve cuando el oyente de `conversation_message` ya está registrado. */
  watchMessages(onMessage: (message: Message) => void): Promise<() => void>;
}

const target = { target: { kind: 'WebviewWindow', label: 'panel' } } as const;

export const nativeConversationApi: ConversationApi = {
  list: () => invoke('list_conversations'),
  rename: (conversationId, title) => invoke('rename_conversation', { conversationId, title }),
  search: (query, offset, limit) => invoke('search_conversations', { query, offset, limit }),
  saveMarkdown: (markdown, dialogTitle) => invoke('save_conversation_markdown', { markdown, dialogTitle }),
  messages: (conversationId) => invoke('get_messages', { conversationId }),
  create: (title) => invoke('create_conversation', { title }),
  append: (conversationId, content, images) => invoke('append_message', { conversationId, content, ...(images?.length ? { images } : {}) }),
  remove: (conversationId, deleteTasks) => invoke('delete_conversation', { conversationId, deleteTasks }),
  attach: (conversationId, taskId) => invoke('attach_task', { conversationId, taskId }),
  pin: (conversationId, pinned) => invoke('set_conversation_pinned', { conversationId, pinned }),
  approve: (conversationId, level) => invoke('set_conversation_approval', { conversationId, level }),
  setProject: (conversationId, projectId) => invoke('set_conversation_project', { conversationId, projectId }),
  reply(conversationId, onFragment, onDetail, previousId, confirmEffects = false) {
    const fragments = new Channel<ChatFragment>();
    fragments.onmessage = ({ text, detail }) => (detail ? onDetail(detail) : onFragment(text));
    return previousId
      ? invoke('chat_repeat', { conversationId, previousId, confirmEffects, fragments })
      : invoke('chat_reply', { conversationId, fragments });
  },
  cancelReply: (conversationId) => invoke('chat_cancel', { conversationId }),
  async watchMessages(onMessage) {
    const stop = await listen<Message>(CONVERSATION_MESSAGE_EVENT, ({ payload }) => onMessage(payload), target);
    return () => stop();
  },
};

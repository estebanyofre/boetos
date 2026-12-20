import { invoke } from '@tauri-apps/api/core';
import type { ChatConfigView, ChatModelView } from '../shared/ipc.generated';

/**
 * Modelos que ofrece el proveedor del chat ya guardado (los pide al proveedor con su
 * clave del almacén del SO). Devuelve una lista vacía si no hay proveedor configurado o
 * si no se pudo consultar: la pantalla cae entonces a un campo de texto.
 */
export async function savedChatModels(): Promise<ChatModelView[]> {
  try {
    const view = await invoke<ChatConfigView>('chat_get_config');
    if (!view.config) return [];
    return await invoke<ChatModelView[]>('chat_list_models', { config: view.config });
  } catch {
    return [];
  }
}

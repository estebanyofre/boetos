import { invoke } from '@tauri-apps/api/core';
import type { ChatConfigView, ChatGptView } from '../shared/ipc.generated';

/**
 * Sesión de ChatGPT vista por el panel, compartida entre Ajustes y la conversación.
 * `selected` indica que el proveedor guardado es la cuenta de ChatGPT.
 */
export const chatgpt = $state<{ view?: ChatGptView; selected: boolean }>({ selected: false });

/** Abre en el navegador la página de ChatGPT donde se ve y limita el consumo. */
export const openUsage = () => void invoke('chatgpt_open_usage').catch(() => {});

/** Vuelve a leer proveedor y sesión; un fallo deja lo último conocido. */
export async function refreshChatGpt(): Promise<void> {
  try {
    const config = await invoke<ChatConfigView>('chat_get_config');
    chatgpt.selected = config.config?.kind === 'chat_gpt';
    if (chatgpt.selected) chatgpt.view = await invoke<ChatGptView>('chatgpt_get');
  } catch {
    // La conversación muestra sus propios errores.
  }
}

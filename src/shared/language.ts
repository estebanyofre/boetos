import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { setLanguage } from './i18n.svelte';

/**
 * Usa en esta ventana el idioma elegido en Ajustes y lo sigue cuando cambia. Sin host, o si no
 * responde, queda el que tenía. Devuelve cómo dejar de seguirlo.
 */
export function watchLanguage(): () => void {
  if (!isTauri()) return () => {};
  const load = async () => {
    try {
      const language = await invoke<unknown>('get_language');
      if (language === 'es' || language === 'en') setLanguage(language);
    } catch { /* queda el idioma actual */ }
  };
  const stop = listen('language_changed', () => void load());
  void load();
  return () => void stop.then((off) => off());
}

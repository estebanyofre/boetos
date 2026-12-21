import { invoke, isTauri } from '@tauri-apps/api/core';

/**
 * Informa al host un cambio de ajustes de interfaz hecho por la persona (solo el panel puede;
 * en el navegador de demostración o en el avatar no hace nada). Es de mejor esfuerzo: si el
 * host no responde, el valor sigue rigiendo en el almacenamiento local del panel.
 * `patch` va de clave del registro (`sounds.on`, `listen.live`…) a valor.
 */
export function pushUi(patch: Record<string, unknown>) {
  if (!isTauri() || !location.pathname.endsWith('panel.html')) return;
  void invoke('ui_settings_set', { patch }).catch(() => {});
}

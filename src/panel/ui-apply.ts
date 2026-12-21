import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { loadSfx, saveSfx } from '../shared/avatar/sfx';
import { setLanguage } from '../shared/i18n.svelte';
import { pushUi } from '../shared/ui-sync';
import { getReducedMotion, setReducedMotion } from '../shared/visual-host';
import { listenPrefs, saveListenPrefs } from './listen.svelte';
import { setPanelSize, sizePresets, type SizePreset } from './window-size';

/** Valores locales como pares clave del registro → valor, para informarlos al host. */
function local(): Record<string, unknown> {
  const sfx = loadSfx();
  return {
    'sounds.on': sfx.on,
    'sounds.volume': sfx.volume,
    'motion.reduced': getReducedMotion(),
    'listen.live': listenPrefs.live,
    'listen.silence_seconds': listenPrefs.silenceSeconds,
    'listen.ack': listenPrefs.ack,
    'listen.wake_phrase': listenPrefs.wakePhrase,
  };
}

/** Aplica un ajuste que el host cambió (el agente o la sincronización inicial) a la copia local. */
export function applyUi(key: string, value: unknown) {
  switch (key) {
    case 'sounds.on': if (typeof value === 'boolean') saveSfx({ ...loadSfx(), on: value }); break;
    case 'sounds.volume': if (typeof value === 'number') saveSfx({ ...loadSfx(), volume: value }); break;
    case 'motion.reduced': if (typeof value === 'boolean') setReducedMotion(value); break;
    case 'listen.live': if (typeof value === 'boolean') { listenPrefs.live = value; saveListenPrefs(); } break;
    case 'listen.silence_seconds': if (typeof value === 'number') { listenPrefs.silenceSeconds = value; saveListenPrefs(); } break;
    case 'listen.ack': if (typeof value === 'boolean') { listenPrefs.ack = value; saveListenPrefs(); } break;
    case 'listen.wake_phrase': if (typeof value === 'string') { listenPrefs.wakePhrase = value; saveListenPrefs(); } break;
    case 'panel.size':
      if (typeof value === 'string' && value in sizePresets) {
        const size = sizePresets[value as SizePreset];
        void setPanelSize(size.width, size.height);
      }
      break;
    case 'language': if (value === 'es' || value === 'en') setLanguage(value); break;
  }
}

/**
 * Al abrir el panel: el host manda lo que tiene guardado; lo que el host no tiene todavía
 * (valores de antes de esta función) se le informa desde el almacenamiento local.
 */
export async function syncUiFromHost() {
  try {
    const stored = await invoke<Record<string, unknown>>('ui_settings_get');
    const mine = local();
    const missing: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(mine)) {
      if (key in stored) applyUi(key, stored[key]);
      else missing[key] = value;
    }
    if (Object.keys(missing).length) pushUi(missing);
  } catch { /* sin host: rige la copia local */ }
}

/**
 * Sigue lo que el agente cambia o pide abrir. `onopen` recibe la pestaña de Ajustes pedida.
 * Devuelve cómo dejar de seguirlo.
 */
export async function watchAgent(onopen: (tab: string) => void): Promise<() => void> {
  const stops = await Promise.all([
    listen<{ id: string; value: unknown }>('agent_setting', (e) => applyUi(e.payload.id, e.payload.value)),
    listen<{ tab: string }>('agent_open_settings', (e) => onopen(e.payload.tab)),
  ]);
  return () => stops.forEach((stop) => stop());
}

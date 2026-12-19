import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { OrchestraAction, OrchestraView, RunStepView } from '../shared/ipc.generated';

/** Foto compartida de agentes, disparadores y ejecuciones; se refresca sola con `orchestra_changed`. */
export const orchestra = $state<{ view: OrchestraView | undefined; error: string }>({ view: undefined, error: '' });

let started = false;
let refreshing = false;
let again = false;

/**
 * Aplica una operación y deja la foto vigente en `orchestra.view`.
 * Devuelve `false` y el código estable en `orchestra.error` si el host la rechaza.
 */
export async function act(request: OrchestraAction): Promise<boolean> {
  try {
    orchestra.view = await invoke<OrchestraView>('orchestra_manage', { request });
    orchestra.error = '';
    return true;
  } catch (failure) {
    orchestra.error = String(failure);
    return false;
  }
}

/** Relee la foto; los avisos que llegan mientras tanto se juntan en una sola relectura. */
async function refresh() {
  if (refreshing) { again = true; return; }
  refreshing = true;
  do {
    again = false;
    await act({ action: 'list' });
  } while (again);
  refreshing = false;
}

/** Empieza a escuchar al host (una sola vez) y carga la primera foto. */
export function startOrchestra() {
  if (started) return;
  started = true;
  void refresh();
  void listen('orchestra_changed', () => void refresh());
}

/** Registro paso a paso de una ejecución. */
export function runSteps(id: string): Promise<RunStepView[]> {
  return invoke<RunStepView[]>('orchestra_run_steps', { id });
}

/** Hora corta local de un instante en segundos Unix. */
export function clock(seconds: number | null | undefined): string {
  return seconds ? new Date(seconds * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : '';
}

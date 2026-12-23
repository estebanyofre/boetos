import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { locale, t } from '../shared/i18n.svelte';
import type { OrchestraAction, OrchestraView, RunStepView, RunView } from '../shared/ipc.generated';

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

/** Cantidad abreviada en el idioma activo («12,3 mil», «1 M»). */
function compact(value: number): string {
  return new Intl.NumberFormat(locale.lang, { notation: 'compact', maximumFractionDigits: 1 }).format(value);
}

/**
 * Tokens de una ejecución para la lista, con «≈» si parte se calculó; vacío si todavía no
 * gastó o es anterior al registro de consumo.
 */
export function tokens(run: RunView): string {
  const total = run.input_tokens + run.output_tokens;
  return total ? t('activity.tokens', { count: (run.tokens_estimated ? '≈' : '') + compact(total) }) : '';
}

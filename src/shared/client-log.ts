import { invoke } from '@tauri-apps/api/core';

/** Tope de caracteres por entrada; el host vuelve a acotar y limita la frecuencia. */
const MAX_CHARS = 1500;

function describe(value: unknown): string {
  if (value instanceof Error) return `${value.name}: ${value.message}\n${value.stack ?? ''}`;
  if (typeof value === 'string') return value;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

/** Envía una entrada al registro del host; nunca lanza ni espera. Sin host nativo no hace nada. */
export function clientLog(level: 'error' | 'warn', value: unknown): void {
  if (!('__TAURI_INTERNALS__' in window)) return;
  void invoke('client_log', { level, message: describe(value).slice(0, MAX_CHARS) }).catch(() => {});
}

/**
 * Reenvía los errores no capturados de la página al archivo de registro, junto con los del host.
 * No incluir datos de la persona: solo se mandan el mensaje y la pila del error.
 */
export function installClientLog(): void {
  window.addEventListener('error', (event) =>
    clientLog('error', event.error ?? `${event.message} (${event.filename}:${event.lineno})`));
  window.addEventListener('unhandledrejection', (event) => clientLog('error', event.reason));
}

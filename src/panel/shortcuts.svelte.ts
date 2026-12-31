import { invoke } from '@tauri-apps/api/core';
import { lookup, t } from '../shared/i18n.svelte';
import type { ShortcutAction, ShortcutView } from '../shared/ipc.generated';

/** Los atajos globales como los informa el host; vacío hasta la primera lectura. */
export const shortcuts = $state<{ items: ShortcutView[] }>({ items: [] });

/** Hay un atajo asignado que el sistema no dio: la persona tiene que verlo sin buscarlo. */
export function unregistered(): boolean {
  return shortcuts.items.some((item) => item.accelerator !== '' && !item.registered);
}

/** Relee los atajos; propaga el error del host. */
export async function loadShortcuts(): Promise<void> {
  shortcuts.items = await invoke<ShortcutView[]>('get_shortcuts');
}

/**
 * Cambia un atajo. Sin `accelerator` vuelve al de fábrica; vacío lo deja sin asignar.
 * Rechaza con el código del host y en ese caso sigue el anterior.
 */
export async function setShortcut(action: ShortcutAction, accelerator?: string): Promise<void> {
  shortcuts.items = await invoke<ShortcutView[]>('set_shortcut', { action, accelerator });
}

/** Suelta o retoma los atajos mientras se captura una combinación. */
export function captureShortcut(active: boolean): Promise<void> {
  return invoke('capture_shortcut', { active });
}

/** Teclas que solas no forman un atajo. */
const MODIFIERS = /^(Control|Shift|Alt|Meta|OS)(Left|Right)?$|^AltGraph$/;

/** La combinación de un `keydown` como la entiende el host; `undefined` si solo hay modificadores. */
export function acceleratorFrom(event: Pick<KeyboardEvent, 'code' | 'key' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>): string | undefined {
  if (!event.code || MODIFIERS.test(event.key) || MODIFIERS.test(event.code)) return;
  const modifiers = [
    event.ctrlKey && 'Control',
    event.altKey && 'Alt',
    event.shiftKey && 'Shift',
    event.metaKey && 'Super',
  ].filter(Boolean);
  return [...modifiers, event.code].join('+');
}

/** La combinación para leer, con los nombres de las teclas del sistema de la persona. */
export function shortcutLabel(accelerator: string, mac = /Mac/.test(navigator.userAgent)): string {
  if (!accelerator) return t('shortcut.none');
  return accelerator.split('+').map((part) => {
    if (part === 'CommandOrControl') return mac ? '⌘' : 'Ctrl';
    if (part === 'Control') return 'Ctrl';
    if (part === 'Super') return mac ? '⌘' : 'Win';
    const name = part.replace(/^(Key|Digit)(?=.$)/, '');
    return lookup(`shortcut.key.${name}`, undefined, name);
  }).join('+');
}

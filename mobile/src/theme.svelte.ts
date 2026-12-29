/** El tema elegido en la PC (ADR-0021): mismos colores y personaje que el escritorio. */

import { invoke } from '@tauri-apps/api/core';
import type { ThemePaletteView } from '../../src/shared/ipc.generated';
import { paletteVariables } from '../../src/shared/theme/theme.svelte';
import { language } from './texts.ts';

interface Theme {
  id: string;
  palette: ThemePaletteView;
  greeting: Record<string, string>;
  svg: string | null;
}

const KEY = 'theme';

/** `svg` en `null` es el robot integrado. */
export const look = $state<{ svg: string | null; greeting: string }>({ svg: null, greeting: '' });

function apply(theme: Theme) {
  for (const [name, value] of Object.entries(paletteVariables(theme.palette))) {
    document.documentElement.style.setProperty(name, value);
  }
  look.svg = theme.svg;
  look.greeting = theme.greeting[language] ?? '';
}

/** El último recibido, para que la pantalla de bloqueo ya se vea con él. */
export function restoreTheme() {
  try {
    const saved = localStorage.getItem(KEY);
    if (saved) apply(JSON.parse(saved) as Theme);
  } catch {
    localStorage.removeItem(KEY);
  }
}

/** Pide el tema a la PC. Si no contesta (o es una versión anterior) queda el que había. */
export async function syncTheme() {
  try {
    const theme = await invoke<Theme>('theme');
    apply(theme);
    localStorage.setItem(KEY, JSON.stringify(theme));
  } catch {
    // Un tema nunca es motivo para mostrar un error.
  }
}

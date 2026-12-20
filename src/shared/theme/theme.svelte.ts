import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ThemeAction, ThemeListView, ThemePaletteView, ThemeView } from '../ipc.generated';
import { setSfxTone } from '../avatar/sfx';

/** Tema integrado de respaldo: el mismo que empaqueta el host (`src-tauri/themes/boetos-robot`). */
export const ROBOT_THEME: ThemeView = {
  id: 'boetos-robot',
  builtin: true,
  name: { es: 'Boetos (robot teal)', en: 'Boetos (teal robot)' },
  greeting: {},
  palette: {
    base: '#0b1a24', surface: '#10252f', line: '#28414c', ink: '#edfaf8', muted: '#a4bfca',
    accent: '#a9f4dd', accent_ink: '#0f3440', bar: '#0e222c', hover: '#173540', active: '#173a43',
    raised: '#1b3641', raised_hover: '#244753', outline: '#3b5c67', field: '#132f3a',
  },
  appear: { kind: 'ring', color: '#a6fff2', particles: 10, duration_ms: 800 },
  vanish: { kind: 'ring', color: '#a6fff2', particles: 10, duration_ms: 850 },
  pitch: 1,
  wave: '',
  silhouette: [],
  svg: null,
};

/** Tema vigente de esta ventana. Cambia en vivo cuando el host avisa `theme_changed`. */
export const active = $state<{ theme: ThemeView }>({ theme: ROBOT_THEME });

type Rgb = [number, number, number];

function parse(hex: string): Rgb {
  const h = hex.slice(1);
  const full = h.length === 3 ? [...h].map((c) => c + c).join('') : h;
  return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16)) as Rgb;
}

/** Mezcla `a` con `b` en la proporción `amount` (0 = `a`, 1 = `b`). */
export function mix(a: string, b: string, amount: number): string {
  const [x, y] = [parse(a), parse(b)];
  const channel = (i: number) => Math.round(x[i] + (y[i] - x[i]) * amount).toString(16).padStart(2, '0');
  return `#${channel(0)}${channel(1)}${channel(2)}`;
}

/**
 * Variables CSS de una paleta. Las seis opcionales que el tema no define se derivan de
 * las siete obligatorias, para que un tema mínimo igual se vea coherente.
 */
export function paletteVariables(p: ThemePaletteView): Record<string, string> {
  return {
    '--base': p.base, '--surface': p.surface, '--line': p.line, '--ink': p.ink,
    '--muted': p.muted, '--aqua': p.accent, '--accent-ink': p.accent_ink,
    '--bar': p.bar ?? mix(p.base, p.surface, 0.5),
    '--hover': p.hover ?? mix(p.surface, p.accent, 0.12),
    '--active': p.active ?? mix(p.surface, p.accent, 0.2),
    '--raised': p.raised ?? mix(p.surface, p.accent, 0.16),
    '--raised-hover': p.raised_hover ?? mix(p.surface, p.accent, 0.26),
    '--outline': p.outline ?? mix(p.line, p.accent, 0.3),
    '--field': p.field ?? mix(p.surface, p.accent, 0.04),
    '--accent-hover': mix(p.accent, '#ffffff', 0.35),
  };
}

/** Aplica el tema a esta ventana: colores, tono de sonido y estado reactivo. */
export function applyTheme(theme: ThemeView, root: HTMLElement = document.documentElement) {
  for (const [name, value] of Object.entries(paletteVariables(theme.palette))) {
    root.style.setProperty(name, value);
  }
  root.dataset.theme = theme.id;
  setSfxTone(theme.pitch, theme.wave);
  active.theme = theme;
}

/**
 * Pide el tema por defecto al host y lo aplica. Fuera de la app nativa, o si el host no
 * responde, se queda el integrado: un tema nunca puede dejar la ventana sin estilo.
 */
export async function loadActiveTheme(): Promise<void> {
  if (!isTauri()) return applyTheme(ROBOT_THEME);
  try {
    const theme = await invoke<ThemeView | undefined>('get_active_theme');
    applyTheme(theme && theme.palette ? theme : ROBOT_THEME);
  } catch (error) {
    console.warn('tema: se usa el integrado', error);
    applyTheme(ROBOT_THEME);
  }
}

/** Carga el tema y lo mantiene al día; devuelve la función que deja de escucharlo. */
export function watchTheme(): () => void {
  void loadActiveTheme();
  if (!isTauri()) return () => {};
  const stop = listen('theme_changed', () => void loadActiveTheme());
  return () => void stop.then((off) => off());
}

/** Operaciones del panel sobre los temas; devuelve la lista vigente con los avisos. */
export function manageThemes(request: ThemeAction): Promise<ThemeListView> {
  return invoke<ThemeListView>('theme_manage', { request });
}

/** Nombre del tema en el idioma pedido, con respaldo en español, inglés o el id. */
export function themeName(theme: ThemeView, lang: string): string {
  return theme.name[lang] ?? theme.name.es ?? theme.name.en ?? theme.id;
}

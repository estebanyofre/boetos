import type { LanguageSetting } from './ipc.generated';
import { en } from './locales/en';
import { es, type MessageKey } from './locales/es';

export type { MessageKey };
const dictionaries: Record<LanguageSetting, Record<string, string>> = { es, en };

/** Idioma activo; las plantillas que llaman a `t` se actualizan al cambiarlo. */
export const locale = $state<{ lang: LanguageSetting }>({ lang: 'es' });

export function setLanguage(lang: LanguageSetting) {
  locale.lang = lang;
  document.documentElement.lang = lang;
}

function fill(text: string, args?: Record<string, string | number>) {
  return args ? text.replace(/\{(\w+)\}/g, (_, name: string) => String(args[name] ?? '')) : text;
}

export function t(key: MessageKey, args?: Record<string, string | number>) {
  return fill(dictionaries[locale.lang][key] ?? es[key], args);
}

/** Para claves que llegan del host (códigos de error, `message_key`); devuelve `fallback` si no existen. */
export function lookup(key: string, args?: Record<string, string | number>, fallback = key) {
  const text = dictionaries[locale.lang][key] ?? (es as Record<string, string>)[key];
  return text === undefined ? fallback : fill(text, args);
}

/** Texto de un evento: `message_key` + `message_args`; sólo se aceptan argumentos escalares. */
export function eventMessage(key: string, args: unknown, fallback: string) {
  const scalars: Record<string, string | number> = {};
  if (typeof args === 'object' && args !== null && !Array.isArray(args)) {
    for (const [name, value] of Object.entries(args)) {
      if (typeof value === 'string' || typeof value === 'number') scalars[name] = value;
    }
  }
  return lookup(key, scalars, fallback);
}

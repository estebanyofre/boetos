/** Formato de fechas, duraciones y disparadores en lenguaje llano (TK #57). */

/** Un cron de cinco campos en palabras para los casos comunes; si no, el texto tal cual. */
export function cronWords(cron: string, lang: 'es' | 'en' = 'es'): string {
  const parts = cron.trim().split(/\s+/);
  if (parts.length !== 5) return cron;
  const [minute, hour, dom, month, dow] = parts;
  const es = lang === 'es';
  const clock = (h: string, m: string) => `${h.padStart(2, '0')}:${m.padStart(2, '0')}`;
  if (/^\*\/\d+$/.test(minute) && hour === '*' && dom === '*' && month === '*' && dow === '*') {
    const n = minute.slice(2);
    return es ? `cada ${n} min` : `every ${n} min`;
  }
  if (/^\d+$/.test(minute) && /^\d+$/.test(hour) && dom === '*' && month === '*') {
    const at = clock(hour, minute);
    if (dow === '*') return es ? `todos los días a las ${at}` : `every day at ${at}`;
    if (dow === '1-5') return es ? `de lunes a viernes a las ${at}` : `on weekdays at ${at}`;
  }
  if (/^\d+$/.test(minute) && hour === '*' && dom === '*' && month === '*' && dow === '*') {
    return es ? `cada hora, al minuto ${minute}` : `every hour, at minute ${minute}`;
  }
  return cron;
}

/** Duración en milisegundos: `850 ms`, `4,2 s`, `3 min`. */
export function durationText(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1).replace('.', ',')} s`;
  return `${Math.round(ms / 60_000)} min`;
}

/** Fecha y hora local de un instante en segundos Unix. */
export function dateTime(seconds: number, lang: string): string {
  return new Date(seconds * 1000).toLocaleString(lang, { dateStyle: 'short', timeStyle: 'short' });
}

/** Formato corto y estable de un valor JSON, recortado. */
export function preview(value: unknown, max = 400): string {
  if (value === null || value === undefined) return '';
  const text = typeof value === 'string' ? value : JSON.stringify(value, null, 2);
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

/** Un disparador en una línea para la lista: cron en palabras, «cada 10m si cambia»… */
export function triggerLine(trigger: { type: string; params?: unknown }, lang: 'es' | 'en' = 'es'): string {
  const es = lang === 'es';
  const params = (trigger.params ?? {}) as { cron?: string; every?: string; event?: string; path?: string };
  switch (trigger.type.split('@')[0]) {
    case 'trigger.manual': return es ? 'a mano' : 'manual';
    case 'trigger.agent': return es ? 'cuando lo pide el agente' : 'when the agent asks';
    case 'trigger.schedule': return cronWords(params.cron ?? '', lang);
    case 'trigger.interval': return es ? `cada ${params.every}` : `every ${params.every}`;
    case 'trigger.poll': return es ? `cada ${params.every} si cambia` : `every ${params.every} if it changes`;
    case 'trigger.hook': return es ? `ante el evento ${params.event}` : `on ${params.event}`;
    case 'trigger.webhook': return 'webhook';
    case 'trigger.file_watch': return es ? `cambios en ${params.path}` : `changes in ${params.path}`;
    default: return trigger.type;
  }
}

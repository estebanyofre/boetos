/**
 * Las alarmas del teléfono para los recordatorios de la PC (ADR-0022): Android las hace sonar con
 * la app cerrada, sin conexión y tras un reinicio.
 */

import { invoke } from '@tauri-apps/api/core';
import { cancel, createChannel, Importance, isPermissionGranted, requestPermission } from '@tauri-apps/plugin-notification';
import { reminderChanges, type Reminder } from './state.ts';
import { t } from './texts.ts';

const KEY = 'reminders';
const CHANNEL = 'reminders';

/** Los que quedaron programados la última vez. */
function scheduled(): Reminder[] {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? '[]') as Reminder[];
  } catch {
    return [];
  }
}

async function apply(wanted: Reminder[]) {
  const { stale, upcoming } = reminderChanges(scheduled(), wanted, Date.now());
  if (stale.length) await cancel(stale);
  if (upcoming.length) {
    if (!(await isPermissionGranted()) && (await requestPermission()) !== 'granted') {
      throw 'notifications';
    }
    await createChannel({ id: CHANNEL, name: t('reminders'), importance: Importance.High, vibration: true });
    const notifications = upcoming.map((reminder) => {
      const notification = {
        id: reminder.id,
        channelId: CHANNEL,
        title: 'Boetos',
        body: reminder.text,
        schedule: { at: { date: new Date(reminder.at * 1000), repeating: false, allowWhileIdle: true } },
      };
      // El plugin guarda este campo para reprogramar tras un reinicio y no lo completa solo.
      return { ...notification, sourceJson: JSON.stringify(notification) };
    });
    // `batch` y no `notify`: es la única que además las guarda.
    await invoke('plugin:notification|batch', { notifications });
  }
  localStorage.setItem(KEY, JSON.stringify(upcoming));
}

/** De a una: dos sincronizaciones a la vez se pisarían lo programado. */
let queue: Promise<unknown> = Promise.resolve();

function queued(work: () => Promise<void>): Promise<void> {
  const next = queue.then(work);
  queue = next.catch(() => {});
  return next;
}

/**
 * Pide los recordatorios a la PC, los entrega a `listed` y deja las alarmas iguales. Falla solo
 * con `'notifications'` (hay recordatorios y no se pueden mostrar); si la PC no contesta quedan
 * las alarmas y la lista que había.
 */
export function syncReminders(listed: (items: Reminder[]) => void): Promise<void> {
  return queued(async () => {
    const wanted = await invoke<Reminder[]>('reminders').catch(() => null);
    if (!wanted) return;
    listed(wanted);
    await apply(wanted);
  });
}

/** Al desvincular: no queda ninguna alarma de esa PC. */
export function clearReminders(): Promise<void> {
  return queued(() => apply([])).catch(() => {});
}

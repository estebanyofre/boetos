import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { pushUi } from './ui-sync';
import {
  SCHEMA_VERSION,
  type AvatarPoint,
  type AvatarScaleEvent,
  type DemoActivity,
  type GestureEvent as GesturePayload,
  type GestureVelocity,
  type HitRegion,
  type ShellSnapshot,
  type WindowVisibility,
} from './ipc.generated';

export type { DemoStage, DemoState, DemoActivity, AvatarPoint as Point, AvatarScaleEvent } from './ipc.generated';

const gestureEvents = [
  'gesture_click', 'gesture_drag_started', 'gesture_hang_started', 'gesture_released', 'gesture_cancelled',
] as const;
export type GestureEvent = typeof gestureEvents[number];

export const idle: DemoActivity = { state: 'idle', stage: null };
export const native = isTauri();
const browserEvent = 'boetos:demo-activity';
const motionEvent = 'boetos:reduced-motion';
const listeningEvent = 'boetos:listening';
const stopListeningEvent = 'boetos:stop-listening';
const wakeEvent = 'boetos:wake';
const chatPhaseEvent = 'boetos:chat-phase';
const fragmentEvent = 'boetos:demo-fragment';

type ShellListeners = {
  activity: (value: DemoActivity) => void;
  visibility: (value: boolean) => void;
  gesture?: (event: GestureEvent, grip: AvatarPoint) => void;
  error: (error: unknown) => void;
};

export function watchShell(windowLabel: 'avatar' | 'panel', handlers: ShellListeners) {
  const unlisten: UnlistenFn[] = [];
  let closed = false;
  const add = (cleanup: UnlistenFn) => closed ? cleanup() : unlisten.push(cleanup);

  if (native) {
    const target = { target: { kind: 'WebviewWindow', label: windowLabel } } as const;
    let gotActivity = false;
    let gotVisibility = false;
    const subscriptions = [
      listen<DemoActivity>('demo_activity', ({ payload }) => {
        gotActivity = true;
        handlers.activity(payload);
      }, target).then(add),
      listen<WindowVisibility>('window_visibility', ({ payload }) => {
        gotVisibility = true;
        handlers.visibility(payload.visible);
      }, target).then(add),
    ];
    if (handlers.gesture) {
      for (const name of gestureEvents) {
        subscriptions.push(listen<GesturePayload>(name, ({ payload }) => {
          handlers.gesture?.(name, payload.grip);
        }, target).then(add));
      }
    }
    void Promise.all(subscriptions).then(async () => {
      if (closed) return;
      const snapshot = await invoke<ShellSnapshot>('get_shell_snapshot');
      if (closed) return;
      if (snapshot.schema_version !== SCHEMA_VERSION) throw new Error('Versión de IPC incompatible');
      if (!gotActivity) handlers.activity(snapshot.activity);
      if (!gotVisibility) handlers.visibility(snapshot.visible);
    }).catch((error: unknown) => {
      if (!closed) handlers.error(error);
    });
  } else {
    const demoVisibility = 'boetos:demo-visibility';
    const refreshVisibility = () => {
      let forced: string | null = null;
      try { forced = localStorage.getItem(demoVisibility); } catch { /* sin almacenamiento */ }
      handlers.visibility(forced === 'false' ? false : !document.hidden);
    };
    const storedActivity = (event: StorageEvent) => {
      if (event.key === browserEvent) handlers.activity(readBrowserActivity());
      if (event.key === demoVisibility) refreshVisibility();
    };
    document.addEventListener('visibilitychange', refreshVisibility);
    window.addEventListener('storage', storedActivity);
    add(() => document.removeEventListener('visibilitychange', refreshVisibility));
    add(() => window.removeEventListener('storage', storedActivity));
    handlers.activity(readBrowserActivity());
    refreshVisibility();
  }
  return () => {
    closed = true;
    unlisten.forEach((cleanup) => cleanup());
  };
}

function readBrowserActivity(): DemoActivity {
  try {
    return JSON.parse(localStorage.getItem(browserEvent) ?? 'null') ?? idle;
  } catch {
    return idle;
  }
}

export async function publishActivity(activity: DemoActivity) {
  if (native) await invoke('set_demo_activity', { activity });
  else localStorage.setItem(browserEvent, JSON.stringify(activity));
}

export function publishDemoFragment() {
  localStorage.setItem(fragmentEvent, `${performance.timeOrigin + performance.now()}`);
}

export function watchDemoFragments(update: (value: number) => void) {
  const onStorage = (event: StorageEvent) => {
    if (event.key === fragmentEvent && event.newValue !== null) update(Number(event.newValue));
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

export function watchReducedMotion(update: (value: boolean) => void) {
  const preference = matchMedia('(prefers-reduced-motion: reduce)');
  let manual = localStorage.getItem(motionEvent) === 'true';
  const refresh = () => update(preference.matches || manual);
  const onPreference = (event: Event) => {
    manual = (event as CustomEvent<boolean>).detail;
    refresh();
  };
  const onStorage = (event: StorageEvent) => {
    if (event.key !== motionEvent) return;
    manual = event.newValue === 'true';
    refresh();
  };

  preference.addEventListener('change', refresh);
  window.addEventListener(motionEvent, onPreference);
  window.addEventListener('storage', onStorage);
  refresh();
  return () => {
    preference.removeEventListener('change', refresh);
    window.removeEventListener(motionEvent, onPreference);
    window.removeEventListener('storage', onStorage);
  };
}

/** Qué hace el agente en la respuesta del chat que se está dando. */
export type ChatPhase = 'idle' | 'thinking' | 'writing' | 'tool' | 'speaking';

/**
 * Fase de una respuesta en curso a partir del borrador visible: vacío = razonando;
 * si lo último es la nota de una acción (`> ? …`) = usando una herramienta; si no, escribiendo.
 */
export function chatPhaseOf(draft: string): Exclude<ChatPhase, 'idle' | 'speaking'> {
  const text = draft.trimEnd();
  if (!text) return 'thinking';
  return text.slice(text.lastIndexOf('\n') + 1).startsWith('> \u2699') ? 'tool' : 'writing';
}

/** El panel avisa en qué fase está la respuesta del chat: el avatar la refleja. */
export function setChatPhase(value: ChatPhase) {
  if (localStorage.getItem(chatPhaseEvent) !== value) localStorage.setItem(chatPhaseEvent, value);
}

/** Sigue la fase de la respuesta del chat; al arrancar siempre parte en reposo. */
export function watchChatPhase(update: (value: ChatPhase) => void) {
  localStorage.setItem(chatPhaseEvent, 'idle');
  const onStorage = (event: StorageEvent) => {
    if (event.key === chatPhaseEvent) update((event.newValue as ChatPhase | null) ?? 'idle');
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

/** El panel avisa que el micrófono está abierto (o no): el avatar cambia a «escuchando». */
export function setListening(value: boolean) {
  localStorage.setItem(listeningEvent, String(value));
}

/** Sigue el aviso de micrófono abierto; al arrancar siempre parte apagado. */
export function watchListening(update: (value: boolean) => void) {
  localStorage.setItem(listeningEvent, 'false');
  const onStorage = (event: StorageEvent) => {
    if (event.key === listeningEvent) update(event.newValue === 'true');
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

/** El avatar pide apagar el micrófono (clic en su insignia); el panel, dueño de la escucha, lo hace. */
export function requestStopListening() {
  localStorage.setItem(stopListeningEvent, String(Date.now()));
}

/** Sigue el pedido de apagar el micrófono (no dispara al arrancar). Devuelve cómo dejar de seguirlo. */
export function watchStopListening(stop: () => void) {
  const onStorage = (event: StorageEvent) => {
    if (event.key === stopListeningEvent && event.newValue) stop();
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

/** El panel avisa que se oyó la frase de activación: el avatar reacciona una vez. */
export function signalWake() {
  localStorage.setItem(wakeEvent, String(Date.now()));
}

/** Sigue el aviso de frase de activación oída (no dispara al arrancar). */
export function watchWake(react: () => void) {
  const onStorage = (event: StorageEvent) => {
    if (event.key === wakeEvent && event.newValue) react();
  };
  window.addEventListener('storage', onStorage);
  return () => window.removeEventListener('storage', onStorage);
}

export function setReducedMotion(value: boolean) {
  localStorage.setItem(motionEvent, String(value));
  pushUi({ 'motion.reduced': value });
  window.dispatchEvent(new CustomEvent(motionEvent, { detail: value }));
}

export function getReducedMotion() {
  return localStorage.getItem(motionEvent) === 'true';
}

export function setHitMask(regions: HitRegion[]) {
  return native ? invoke('set_avatar_hit_mask', { regions }) : Promise.resolve();
}

/**
 * Escala vigente del avatar (presets de la bandeja del host): `percent` (25/50/75/100) y
 * `size`, el lado de la ventana en px lógicos. En el navegador no hay eventos del shell:
 * devuelve un desuscriptor sin efecto para que el llamador no bifurque por entorno.
 */
export function watchAvatarScale(onScale: (value: AvatarScaleEvent) => void): Promise<() => void> {
  if (!native) return Promise.resolve(() => {});
  return listen<AvatarScaleEvent>('avatar_scale', ({ payload }) => onScale(payload),
    { target: { kind: 'WebviewWindow', label: 'avatar' } });
}

export function beginGesture(grip: AvatarPoint, sample: (value: GestureVelocity) => void) {
  const velocity = new Channel<GestureVelocity>(sample);
  return invoke<void>('begin_gesture', { grip, velocity });
}

export function showAvatarMenu() {
  return invoke<void>('show_avatar_menu');
}

export function hidePanel() {
  return invoke<void>('hide_panel');
}

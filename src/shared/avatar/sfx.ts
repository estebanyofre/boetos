import { pushUi } from '../ui-sync';
import type { AnimationId } from './catalog';

/**
 * Sonidos del avatar: se sintetizan con Web Audio (sin archivos) y acompañan los cambios de
 * animación y las reacciones. La persona los enciende, apaga y regula en Ajustes › General; la
 * elección vive en `localStorage` (`boetos.sfx`), que comparten el panel y el avatar.
 */

const KEY = 'boetos.sfx';

export interface SfxPrefs {
  /** Interruptor general: apagado, no suena nada. */
  on: boolean;
  /** Volumen general, de 0 a 1. */
  volume: number;
}

const DEFAULTS: SfxPrefs = { on: true, volume: 0.5 };

/** Lee la preferencia guardada; un valor ilegible deja los valores por defecto. */
export function loadSfx(): SfxPrefs {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<SfxPrefs> | null;
    return {
      on: raw?.on ?? DEFAULTS.on,
      volume: Math.min(1, Math.max(0, Number(raw?.volume ?? DEFAULTS.volume))),
    };
  } catch {
    return { ...DEFAULTS };
  }
}

/** Guarda la preferencia; el avatar la relee al sonar, sin reiniciar. */
export function saveSfx(prefs: SfxPrefs) {
  localStorage.setItem(KEY, JSON.stringify(prefs));
  pushUi({ 'sounds.on': prefs.on, 'sounds.volume': prefs.volume });
}

/** Una nota: frecuencia (Hz), cuándo empieza (s), cuánto dura (s) y forma de onda. */
type Note = [hz: number, at: number, length: number, wave?: OscillatorType];

/** Cada animación con sonido, y su melodía corta. Lo que no figura aquí es silencioso. */
const SOUNDS: Partial<Record<AnimationId, Note[]>> = {
  listening: [[784, 0, 0.1], [1047, 0.09, 0.14]],
  thinking: [[392, 0, 0.12, 'triangle'], [440, 0.14, 0.12, 'triangle']],
  tooling: [[220, 0, 0.05, 'square'], [330, 0.07, 0.05, 'square']],
  success: [[523, 0, 0.1], [659, 0.09, 0.1], [784, 0.18, 0.18]],
  success_soft: [[659, 0, 0.1], [880, 0.1, 0.16]],
  error: [[196, 0, 0.18, 'sawtooth'], [147, 0.16, 0.26, 'sawtooth']],
  warning: [[587, 0, 0.1, 'square'], [587, 0.16, 0.1, 'square']],
  tap: [[880, 0, 0.06], [1175, 0.05, 0.08]],
  dragged: [[440, 0, 0.09, 'triangle']],
  grabbed: [[392, 0, 0.1, 'triangle'], [523, 0.07, 0.1, 'triangle']],
  landing: [[247, 0, 0.1, 'triangle'], [185, 0.07, 0.16, 'triangle']],
  standby: [[523, 0, 0.12, 'triangle'], [392, 0.14, 0.12, 'triangle'], [294, 0.28, 0.2, 'triangle']],
};

/** Sonidos de presencia: el avatar aparece (brillo ascendente) o desaparece (descenso suave). */
const EFFECTS: Record<'appear' | 'vanish', Note[]> = {
  appear: [[523, 0, 0.12, 'triangle'], [659, 0.08, 0.12, 'triangle'], [784, 0.16, 0.12, 'triangle'], [1047, 0.24, 0.3]],
  vanish: [[1047, 0, 0.12, 'triangle'], [784, 0.1, 0.12, 'triangle'], [523, 0.2, 0.14, 'triangle'], [330, 0.3, 0.3]],
};

/** Carácter sonoro del tema vigente: multiplica las frecuencias y, si no está vacía, impone la onda. */
let tone: { pitch: number; wave: OscillatorType | '' } = { pitch: 1, wave: '' };

/** Fija el carácter sonoro del tema. `pitch` se acota a 0,5–2; una onda desconocida se ignora. */
export function setSfxTone(pitch: number, wave: string) {
  const known = ['sine', 'triangle', 'square', 'sawtooth'];
  tone = {
    pitch: Math.min(2, Math.max(0.5, Number.isFinite(pitch) ? pitch : 1)),
    wave: known.includes(wave) ? (wave as OscillatorType) : '',
  };
}

/** Mínimo entre dos sonidos, para que un cambio rápido de pose no sea una ráfaga. */
const GAP_MS = 350;

let context: AudioContext | undefined;
/** Notas que todavía no terminaron. */
let sounding = 0;
let lastAt = 0;

/** `true` si esa animación tiene un sonido asociado. */
export function hasSound(pose: AnimationId): boolean {
  return pose in SOUNDS;
}

/**
 * Suena el sonido de una animación si los sonidos están encendidos. Nunca lanza: sin audio
 * disponible o con la política del navegador en contra simplemente no suena.
 */
export function playPoseSound(pose: AnimationId) {
  const notes = SOUNDS[pose];
  if (notes) play(notes);
}

/** Suena el efecto de aparecer o desaparecer, con las mismas reglas que el resto. */
export function playEffectSound(effect: 'appear' | 'vanish') {
  play(EFFECTS[effect]);
}

/**
 * Frecuencia mínima (Hz) tras aplicar el `pitch` del tema. Por debajo, una onda `sine` o
 * `triangle` (sin armónicos) casi no sale por parlantes pequeños y el sonido parece mudo.
 */
const MIN_HZ = 180;

/**
 * Suena una melodía si los sonidos están encendidos y pasó al menos `GAP_MS` desde la anterior.
 * Cada frecuencia se multiplica por el `pitch` del tema y se sube a `MIN_HZ` si queda más grave.
 * Al terminar la última nota suspende el audio: abierto y en silencio gasta CPU todo el día.
 * Nunca lanza: sin audio disponible no suena y no pasa nada.
 */
function play(notes: Note[]) {
  const prefs = loadSfx();
  const nowMs = performance.now();
  if (!prefs.on || prefs.volume <= 0 || nowMs - lastAt < GAP_MS) return;
  lastAt = nowMs;
  try {
    context ??= new AudioContext();
    // Siempre: una suspensión recién pedida todavía no se refleja en `state`.
    void context.resume().catch(() => {});
    const base = context.currentTime;
    const peak = 0.22 * prefs.volume;
    for (const [hz, at, length, wave = 'sine'] of notes) {
      const osc = context.createOscillator();
      const gain = context.createGain();
      osc.type = tone.wave || wave;
      osc.frequency.value = Math.max(MIN_HZ, hz * tone.pitch);
      const start = base + at;
      gain.gain.setValueAtTime(0.0001, start);
      gain.gain.exponentialRampToValueAtTime(Math.max(0.0002, peak), start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + length);
      sounding += 1;
      osc.onended = () => {
        sounding -= 1;
        if (!sounding) void context?.suspend().catch(() => {});
      };
      osc.connect(gain).connect(context.destination);
      osc.start(start);
      osc.stop(start + length + 0.02);
    }
  } catch {
    /* sin audio: no pasa nada */
  }
}

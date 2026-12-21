import { pushUi } from '../shared/ui-sync';
import { createRecognizer, type RecognizerEvents, type SpeechRecognizer } from './recognizers';

/** Preferencias de escucha del panel (no son secretos: viven en el almacenamiento local de la ventana). */
export const listenPrefs = $state({
  /** Muestra en el campo de texto lo que se va entendiendo mientras se habla. */
  live: true,
  /** Segundos de silencio, tras haber hablado, que envían el mensaje solo. 0 lo desactiva. */
  silenceSeconds: 3,
  /** Frase que, en escucha activa, abre un mensaje nuevo. Vacía desactiva la escucha activa. */
  wakePhrase: 'hola boetos',
  /** Al oír la frase de activación, la app dice «te estoy escuchando» en el idioma de la voz. */
  ack: true,
});

/** Confirmación hablada de que se oyó la frase de activación, por idioma de la voz. */
export function ackPhrase(language: string): string {
  return language === 'en' ? "I'm listening to you" : 'Te estoy escuchando';
}

const STORAGE_KEY = 'boetos.listen';

try {
  const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Partial<typeof listenPrefs>;
  if (typeof stored.live === 'boolean') listenPrefs.live = stored.live;
  if (typeof stored.silenceSeconds === 'number') listenPrefs.silenceSeconds = Math.min(30, Math.max(0, stored.silenceSeconds));
  if (typeof stored.ack === 'boolean') listenPrefs.ack = stored.ack;
  if (typeof stored.wakePhrase === 'string') listenPrefs.wakePhrase = stored.wakePhrase.slice(0, 60);
} catch {
  /* sin preferencias guardadas o ilegibles: valores por defecto */
}

/** Guarda las preferencias actuales. */
export function saveListenPrefs() {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify($state.snapshot(listenPrefs)));
    pushUi({ 'listen.live': listenPrefs.live, 'listen.silence_seconds': listenPrefs.silenceSeconds, 'listen.ack': listenPrefs.ack, 'listen.wake_phrase': listenPrefs.wakePhrase });
  } catch {
    /* almacenamiento no disponible: rige solo en esta sesión */
  }
}

/** Minúsculas, sin tildes ni signos: lo que el reconocedor escriba se compara por sonido aproximado. */
export function normalizeWords(text: string): string[] {
  return text
    .toLowerCase()
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .replace(/[^\p{L}\p{N}\s]/gu, ' ')
    .split(/\s+/)
    .filter(Boolean);
}

function distance(a: string, b: string): number {
  const row = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    let prev = row[0];
    row[0] = i;
    for (let j = 1; j <= b.length; j++) {
      const keep = row[j];
      row[j] = Math.min(row[j] + 1, row[j - 1] + 1, prev + (a[i - 1] === b[j - 1] ? 0 : 1));
      prev = keep;
    }
  }
  return row[b.length];
}

/**
 * Busca `phrase` en `text` tolerando errores del reconocedor (hasta ~4 letras de cada 10; 1 en frases cortas).
 * Devuelve el texto que sigue a la frase (puede ser vacío) o `null` si no aparece.
 */
export function afterWakePhrase(text: string, phrase: string): string | null {
  const wanted = normalizeWords(phrase);
  if (!wanted.length) return null;
  const words = text.split(/\s+/).filter(Boolean);
  const heard = words.map((word) => normalizeWords(word).join(''));
  const target = wanted.join('');
  for (let start = 0; start + wanted.length <= words.length; start++) {
    const candidate = heard.slice(start, start + wanted.length).join('');
    if (candidate && distance(candidate, target) <= (target.length < 6 ? 1 : Math.floor(target.length * 0.4))) {
      return words.slice(start + wanted.length).join(' ').trim();
    }
  }
  return null;
}

/** Quita de `text` toda aparición aproximada de `phrase` (el reconocedor puede escribirla distinto). */
export function removePhrase(text: string, phrase: string): string {
  const size = normalizeWords(phrase).length;
  const target = normalizeWords(phrase).join('');
  if (!size || !target) return text;
  const words = text.split(/\s+/).filter(Boolean);
  const heard = words.map((word) => normalizeWords(word).join(''));
  const kept: string[] = [];
  for (let i = 0; i < words.length; ) {
    const candidate = heard.slice(i, i + size).join('');
    if (i + size <= words.length && candidate && distance(candidate, target) <= Math.floor(target.length * 0.3)) i += size;
    else kept.push(words[i++]);
  }
  return kept.join(' ');
}

export type ListenMode = 'off' | 'dictate' | 'wake';

/** Lo que el panel le entrega a la escucha para conectarla con el chat. */
export interface ListenHooks {
  /** Frase que la app dice en este momento (la confirmación), para no dictarla si el micrófono la capta. */
  echo?(): string | undefined;
  /** Se oyó la frase de activación (opcional): el panel suena un aviso y el avatar reacciona. */
  wake?(): void;
  /** Empieza un mensaje dictado: el panel recuerda lo que ya hubiera escrito. */
  begin(): void;
  /** Texto entendido hasta ahora del mensaje en curso (reemplaza al anterior). */
  text(value: string): void;
  /** Mensaje completo listo para enviar. */
  send(value: string): void;
  /** Código de error estable (`mic_denied`, `speech_unavailable`…). La escucha se detiene. */
  error(code: string): void;
  /** `true` mientras la app habla o responde: no se escucha para no oírse a sí misma. */
  busy(): boolean;
  /** Id del motor de voz a texto elegido en Ajustes › Voz (del host o del navegador). */
  engine(): string;
  /** Idioma BCP 47 (por ejemplo `es-AR`). */
  language(): string;
}

const TICK_MS = 100;
const WAKE_QUIET_MS = 2500;
const IDLE_RESET_MS = 6000;
const DICTATE_IDLE_MS = 12000;

/**
 * Dictado con texto en vivo, escucha activa por frase y envío por silencio.
 *
 * No sabe qué motor reconoce: habla con un `SpeechRecognizer` (los del host y el del
 * navegador lo cumplen por igual), así que cambiar de motor en Ajustes › Voz no cambia
 * nada acá. Con un motor de nube, la escucha activa envía a ese servicio todo lo que se
 * hable mientras esté encendida: conviene un motor local.
 */
export class Listener {
  mode = $state<ListenMode>('off');
  /** Lo que se ve en pantalla: esperando la frase, oyendo, dictando o transcribiendo. */
  status = $state<'off' | 'wake' | 'dictating' | 'hearing' | 'transcribing'>('off');

  #hooks?: ListenHooks;
  #recognizer?: SpeechRecognizer;
  #timer?: ReturnType<typeof setInterval>;
  /** Texto de la sesión del reconocedor desde el último `reset()`. */
  #session = '';
  /** Lo dictado antes de la sesión actual dentro del mismo mensaje. */
  #base = '';
  /** Si el mensaje empezó con la frase, se la quita del texto de la sesión. */
  #strip = false;
  #fromWake = false;
  #heard = false;
  #lastVoice = 0;
  #segmentStart = 0;
  #finishing = false;
  #generation = 0;
  /** `true` mientras la app hablaba en el tick anterior: el reconocedor se limpia una sola vez por tramo. */
  #wasBusy = false;

  /** `true` si hay algo escuchando (en cualquier modo). */
  get active() {
    return this.mode !== 'off';
  }

  /** Empieza a dictar ahora (botón del micrófono). Con la escucha activa encendida, salta la frase. */
  async dictate(hooks: ListenHooks) {
    if (this.mode === 'dictate') return;
    if (this.mode === 'wake') {
      this.#recognizer?.reset();
      this.#session = '';
      this.#beginDictation(false);
      return;
    }
    if (!(await this.#open(hooks))) return;
    this.#beginDictation(false);
  }

  /** Enciende la escucha activa: espera la frase configurada para abrir un mensaje. */
  async listen(hooks: ListenHooks) {
    if (this.mode !== 'off' || !listenPrefs.wakePhrase.trim()) return;
    if (!(await this.#open(hooks))) return;
    this.#enterWake();
  }

  /** Termina el dictado en curso y lo envía (suelta el push-to-talk). */
  async finishAndSend() {
    if (this.mode === 'dictate') await this.#finish(true);
  }

  /** Termina el dictado en curso y deja el texto en el campo, sin enviarlo. La escucha activa sigue. */
  async finishDictation() {
    if (this.mode === 'dictate') await this.#finish(false);
  }

  /** Apaga todo: micrófono, reconocedor y temporizadores. */
  stop() {
    this.#generation++;
    if (this.#timer) clearInterval(this.#timer);
    this.#timer = undefined;
    this.#recognizer?.stop();
    this.#recognizer = undefined;
    this.#session = this.#base = '';
    this.#finishing = false;
    this.#wasBusy = false;
    this.mode = 'off';
    this.status = 'off';
  }

  async #open(hooks: ListenHooks): Promise<boolean> {
    this.#hooks = hooks;
    const recognizer = createRecognizer(hooks.engine());
    this.#recognizer = recognizer;
    const events: RecognizerEvents = {
      text: (session) => this.#onText(session),
      voice: () => { this.#lastVoice = Date.now(); this.#heard = true; },
      error: (code) => this.#fail(code),
      busy: () => hooks.busy(),
      language: () => hooks.language(),
      live: () => listenPrefs.live,
    };
    if (!(await recognizer.start(events))) {
      // El reconocedor ya informó el error; solo se limpia lo que quedó armado.
      if (this.#recognizer === recognizer) this.#recognizer = undefined;
      return false;
    }
    this.#timer = setInterval(() => void this.#tick(), TICK_MS);
    return true;
  }

  #enterWake() {
    this.mode = 'wake';
    this.status = 'wake';
    this.#base = this.#session = '';
    this.#strip = false;
    this.#restartSegment();
    this.#recognizer?.reset();
  }

  /** Empieza un mensaje. `fromWake`: la sesión en curso ya trae la frase y se la recorta. */
  #beginDictation(fromWake: boolean) {
    this.#fromWake = this.mode === 'wake' || fromWake;
    this.#strip = fromWake;
    this.#hooks?.begin();
    this.mode = 'dictate';
    this.status = 'dictating';
    this.#base = '';
    this.#restartSegment();
    this.#showText();
  }

  #restartSegment() {
    this.#segmentStart = this.#lastVoice = Date.now();
    this.#heard = false;
  }

  /** Texto del mensaje según la sesión actual (sin la frase de activación). */
  #spoken(session = this.#session): string {
    const text = this.#strip ? (afterWakePhrase(session, listenPrefs.wakePhrase) ?? '') : session.trim();
    return this.#withoutEcho(text);
  }

  /** Quita del dictado la confirmación hablada de la app si el micrófono la volvió a captar. */
  #withoutEcho(text: string): string {
    const phrase = this.#hooks?.echo?.();
    if (!phrase) return text;
    return removePhrase(text, phrase);
  }

  #showText() {
    if (this.mode === 'dictate' && (listenPrefs.live || this.#finishing)) this.#hooks?.text(join(this.#base, this.#spoken()));
  }

  #onText(session: string) {
    if (this.mode === 'off' || this.#finishing) return;
    this.#session = session;
    if (this.mode === 'wake') {
      if (afterWakePhrase(session, listenPrefs.wakePhrase) !== null) {
        this.#hooks?.wake?.();
        this.#beginDictation(true);
      }
      return;
    }
    this.#showText();
  }

  async #tick() {
    if (this.mode === 'off' || this.#finishing || !this.#hooks) return;
    const now = Date.now();
    const quiet = now - this.#lastVoice;
    if (this.#hooks.busy()) {
      // La app habla o responde: lo que suene es ella (incluido «te estoy escuchando»). Se descarta
      // una vez, con la frase de activación incluida, y lo que se diga después empieza limpio.
      if (!this.#wasBusy) {
        this.#wasBusy = true;
        this.#session = '';
        this.#strip = false;
        this.#recognizer?.reset();
        if (this.mode === 'dictate') this.#showText();
      }
      return;
    }
    if (this.#wasBusy) {
      // Terminó de hablar: el reconocedor pudo seguir armando, con retraso, lo que captó de la app.
      // Se descarta también ahora, así lo que llegue desde acá es solo de la persona.
      this.#session = '';
      this.#strip = false;
      this.#recognizer?.reset();
      if (this.mode === 'dictate') this.#showText();
      this.#restartSegment();
    }
    this.#wasBusy = false;
    if (this.mode === 'wake') {
      this.status = this.#heard && quiet < 800 ? 'hearing' : 'wake';
      // Nada que se parezca a la frase y ya hay silencio: se empieza de cero para no acumular.
      if ((this.#session && quiet > WAKE_QUIET_MS) || (this.#heard && quiet > IDLE_RESET_MS)) {
        this.#session = '';
        this.#heard = false;
        this.#recognizer?.reset();
      }
      return;
    }
    const silence = listenPrefs.silenceSeconds * 1000;
    const hasText = this.#heard || this.#base !== '' || this.#spoken() !== '';
    if (silence > 0 && hasText && quiet > silence) {
      await this.#finish(true);
    } else if (this.#fromWake && !hasText && now - this.#segmentStart > DICTATE_IDLE_MS) {
      this.#enterWake();
    }
  }

  /** Cierra el mensaje: pide el texto final, lo deja en el campo y, si `send`, lo envía. */
  async #finish(send: boolean) {
    if (this.mode !== 'dictate' || this.#finishing || !this.#recognizer) return;
    this.#finishing = true;
    const generation = this.#generation;
    try {
      this.status = 'transcribing';
      const final = await this.#recognizer.finish();
      if (generation !== this.#generation) return;
      const full = join(this.#base, this.#spoken(final));
      this.#hooks?.text(full);
      if (send && full.trim()) this.#hooks?.send(full);
      this.#finishing = false;
      if (this.#fromWake) this.#enterWake();
      else this.stop();
    } catch (code) {
      if (generation === this.#generation) this.#fail(typeof code === 'string' ? code : 'unavailable');
    }
  }

  #fail(code: string) {
    const hooks = this.#hooks;
    this.stop();
    hooks?.error(code);
  }
}

function join(base: string, text: string): string {
  return [base, text].map((part) => part.trim()).filter(Boolean).join(' ');
}

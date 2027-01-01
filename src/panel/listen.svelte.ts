import { every } from '../shared/ticker';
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
  /** Hacer callar a la app hablando: `auto` solo con auriculares, `on` siempre, `off` nunca. */
  interrupt: 'auto' as 'auto' | 'on' | 'off',
  /** Al oír la frase de activación, la app dice «te estoy escuchando» en el idioma de la voz. */
  ack: true,
});

/** `true` si la salida de audio por defecto parece ser un auricular (por su nombre). */
export async function usingHeadphones(): Promise<boolean> {
  try {
    const outputs = (await navigator.mediaDevices.enumerateDevices()).filter((device) => device.kind === 'audiooutput');
    const current = outputs.find((device) => device.deviceId === 'default') ?? outputs[0];
    return /head(phone|set)|earbud|airpods|buds|auricular|cascos|casque/i.test(current?.label ?? '');
  } catch {
    return false;
  }
}

/** Confirmación hablada de que se oyó la frase de activación, por idioma de la voz. */
export function ackPhrase(language: string): string {
  return language === 'en' ? "I'm listening to you" : 'Te estoy escuchando';
}

const STORAGE_KEY = 'boetos.listen';

try {
  const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Partial<typeof listenPrefs>;
  if (stored.interrupt === 'on' || stored.interrupt === 'off') listenPrefs.interrupt = stored.interrupt;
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
  /**
   * Código de error estable (`mic_denied`, `speech_unavailable`…). `stopped`: la escucha se detuvo;
   * si no, reintenta sola. `lost`: se cortó el mensaje que se estaba dictando; `partial` es lo que se
   * había entendido (puede ser vacío) y no se envía, porque puede estar a medias.
   */
  error(code: string, outcome: { stopped: boolean; lost: boolean; partial: string }): void;
  /** Volvió a reconocer después de un fallo pasajero. */
  recovered?(): void;
  /** `true` mientras la app habla o responde: no se escucha para no oírse a sí misma. */
  busy(): boolean;
  /** `true` si la voz de la persona puede hacer callar a la app ahora. */
  interruptible?(): boolean;
  /** Hacer callar a la app (y cortar la respuesta en curso). */
  interrupt?(): void;
  /** Id del motor de voz a texto elegido en Ajustes › Voz (del host o del navegador). */
  engine(): string;
  /** Idioma BCP 47 (por ejemplo `es-AR`). */
  language(): string;
}

const TICK_MS = 100;
const WAKE_QUIET_MS = 2500;
const IDLE_RESET_MS = 6000;
const DICTATE_IDLE_MS = 12000;
const RETRY_MIN_MS = 2000;
const RETRY_MAX_MS = 60000;
/** Fallos que reintentar no arregla: hace falta que la persona cambie algo. */
const FATAL = new Set(['mic_denied', 'auth_required', 'invalid_configuration', 'unsupported', 'denied']);

/**
 * Dictado con texto en vivo, escucha activa por frase y envío por silencio.
 *
 * No sabe qué motor reconoce: habla con un `SpeechRecognizer` (los del host y el del
 * navegador lo cumplen por igual), así que cambiar de motor en Ajustes › Voz no cambia
 * nada acá. Con un motor de nube, la escucha activa envía a ese servicio todo lo que se
 * hable mientras esté encendida: conviene un motor local.
 *
 * La escucha activa no depende de que el panel se vea: sigue hasta que se llame a `stop()` o
 * aparezca un fallo que impida seguir. Los pasajeros (red, límite de uso, micrófono
 * desconectado) se reintentan con espera creciente.
 */
export class Listener {
  mode = $state<ListenMode>('off');
  /** Lo que se ve en pantalla: esperando la frase, oyendo, dictando o transcribiendo. */
  status = $state<'off' | 'wake' | 'dictating' | 'hearing' | 'transcribing' | 'retrying'>('off');
  /** `true` con la escucha activa encendida, también mientras se dicta un mensaje dentro de ella. */
  handsFree = $state(false);
  /** Frase vigente. Si se la borra con la escucha encendida, sigue la última hasta apagarla. */
  phrase = $derived.by(() => listenPrefs.wakePhrase.trim() || this.#lastPhrase);

  #hooks?: ListenHooks;
  #recognizer?: SpeechRecognizer;
  #stopTimer?: () => void;
  #lastPhrase = $state('');
  /** `true` mientras se abre el micrófono: evita abrir dos reconocedores a la vez. */
  #opening = false;
  /** `false` si se soltó el push-to-talk antes de que el dictado pedido llegara a empezar. */
  #wanted = false;
  /** Fallos pasajeros seguidos y momento del próximo intento (0 = no hay que reintentar). */
  #failures = 0;
  #retryAt = 0;
  /** Texto de la sesión del reconocedor desde el último `reset()`. */
  #session = '';
  /** Lo dictado antes de la sesión actual dentro del mismo mensaje. */
  #base = '';
  /** Si el mensaje empezó con la frase, se la quita del texto de la sesión. */
  #strip = false;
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
    // Antes de cualquier espera: apretar otra vez mientras abre anula el haber soltado.
    this.#wanted = true;
    if (this.mode === 'wake') {
      if (!this.#recognizer && !(await this.#reopen())) return;
      if (!this.#wanted) return;
      this.#recognizer?.reset();
      this.#session = '';
      this.#beginDictation(false);
      return;
    }
    if (!(await this.#open(hooks))) return;
    if (!this.#wanted) return this.stop();
    this.#beginDictation(false);
  }

  /** Enciende la escucha activa: espera la frase configurada para abrir un mensaje. */
  async listen(hooks: ListenHooks) {
    if (this.mode !== 'off' || this.#opening || !listenPrefs.wakePhrase.trim()) return;
    // Desde ya: si se oculta el panel mientras abre el micrófono, la escucha sigue.
    this.handsFree = true;
    this.#lastPhrase = listenPrefs.wakePhrase.trim();
    if (!(await this.#open(hooks))) return;
    this.#enterWake();
  }

  /**
   * Termina el dictado en curso y lo envía (suelta el push-to-talk). Si el micrófono todavía se
   * está abriendo, se cierra apenas abra y no se envía nada.
   */
  async finishAndSend() {
    if (this.mode === 'dictate') await this.#finish(true);
    else this.#wanted = false;
  }

  /** Termina el dictado en curso y deja el texto en el campo, sin enviarlo. La escucha activa sigue. */
  async finishDictation() {
    if (this.mode === 'dictate') await this.#finish(false);
  }

  /** Apaga todo: micrófono, reconocedor y temporizadores. */
  stop() {
    this.#generation++;
    this.#stopTimer?.();
    this.#stopTimer = undefined;
    this.#recognizer?.stop();
    this.#recognizer = undefined;
    this.#session = this.#base = '';
    this.#finishing = false;
    this.#wasBusy = false;
    this.#failures = this.#retryAt = 0;
    this.handsFree = false;
    this.mode = 'off';
    this.status = 'off';
  }

  /** Abre micrófono y reconocedor. `false` si falló (ya informado) o si se apagó mientras abría. */
  async #open(hooks: ListenHooks): Promise<boolean> {
    if (this.#opening) return false;
    this.#opening = true;
    const generation = this.#generation;
    this.#hooks = hooks;
    const recognizer = createRecognizer(hooks.engine());
    this.#recognizer = recognizer;
    const events: RecognizerEvents = {
      text: (session) => this.#onText(session),
      voice: () => { this.#lastVoice = Date.now(); this.#heard = true; },
      error: (code) => { if (this.#recognizer === recognizer) this.#fail(code); },
      busy: () => hooks.busy(),
      // Solo esperando la frase: dictando, lo que suena es la confirmación de la app.
      interruptible: () => this.mode === 'wake' && (hooks.interruptible?.() ?? false),
      interrupt: () => {
        hooks.interrupt?.();
        this.#wasBusy = false;
        this.#session = '';
        // No hace falta la frase: lo que se está diciendo ya es el mensaje.
        this.#beginDictation(false);
      },
      language: () => hooks.language(),
      live: () => listenPrefs.live,
    };
    let started = false;
    try {
      started = await recognizer.start(events);
    } finally {
      this.#opening = false;
    }
    if (!started || generation !== this.#generation) {
      // Falló (el reconocedor ya lo informó) o se apagó mientras abría: no queda el micrófono tomado.
      recognizer.stop();
      if (this.#recognizer === recognizer) this.#recognizer = undefined;
      return false;
    }
    this.#stopTimer ??= every(TICK_MS, () => void this.#tick());
    return true;
  }

  /** Vuelve a abrir el reconocedor tras un fallo pasajero. `false` si volvió a fallar. */
  async #reopen(): Promise<boolean> {
    if (!this.#hooks || this.#opening) return false;
    this.#retryAt = 0;
    if (!(await this.#open(this.#hooks))) return false;
    this.#enterWake();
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
    const text = this.#strip ? (afterWakePhrase(session, this.phrase) ?? '') : session.trim();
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
    if (this.#failures) {
      this.#failures = 0;
      this.#hooks?.recovered?.();
    }
    if (this.mode === 'wake') {
      if (afterWakePhrase(session, this.phrase) !== null) {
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
    if (!this.#recognizer) {
      if (this.#retryAt && now >= this.#retryAt) await this.#reopen();
      return;
    }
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
    } else if (!hasText && now - this.#segmentStart > DICTATE_IDLE_MS) {
      // Nadie habló: la escucha activa vuelve a esperar la frase; un dictado suelto se apaga.
      if (this.handsFree) this.#enterWake();
      else this.stop();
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
      if (this.handsFree) this.#enterWake();
      else this.stop();
    } catch (code) {
      if (generation === this.#generation) this.#fail(typeof code === 'string' ? code : 'unavailable');
    }
  }

  /** Un fallo pasajero con la escucha activa encendida se reintenta; cualquier otro la detiene. */
  #fail(code: string) {
    const hooks = this.#hooks;
    const lost = this.mode === 'dictate';
    const partial = lost ? join(this.#base, this.#spoken()) : '';
    if (partial) hooks?.text(partial);
    const retry = this.handsFree && this.mode !== 'off' && !FATAL.has(code);
    if (retry) {
      this.#generation++;
      this.#recognizer?.stop();
      this.#recognizer = undefined;
      this.#session = this.#base = '';
      this.#finishing = false;
      this.#retryAt = Date.now() + Math.min(RETRY_MAX_MS, RETRY_MIN_MS * 2 ** Math.min(this.#failures++, 10));
      this.mode = 'wake';
      this.status = 'retrying';
    } else this.stop();
    hooks?.error(code, { stopped: !retry, lost, partial });
  }
}

function join(base: string, text: string): string {
  return [base, text].map((part) => part.trim()).filter(Boolean).join(' ');
}

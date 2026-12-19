import { invoke } from '@tauri-apps/api/core';
import { toBase64 } from './voice.svelte';
import { toWav16k } from './wav';

/** Preferencias de escucha del panel (no son secretos: viven en el almacenamiento local de la ventana). */
export const listenPrefs = $state({
  /** Muestra en el campo de texto lo que se va entendiendo mientras se habla. */
  live: true,
  /** Segundos de silencio, tras haber hablado, que envían el mensaje solo. 0 lo desactiva. */
  silenceSeconds: 3,
  /** Frase que, en escucha activa, abre un mensaje nuevo. Vacía desactiva la escucha activa. */
  wakePhrase: 'hola boetos',
  /** Quién reconoce la voz: el motor de Ajustes › Voz (`host`) o la Web Speech API del navegador (`browser`). */
  engine: 'host' as 'host' | 'browser',
});

const STORAGE_KEY = 'boetos.listen';

try {
  const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Partial<typeof listenPrefs>;
  if (typeof stored.live === 'boolean') listenPrefs.live = stored.live;
  if (typeof stored.silenceSeconds === 'number') listenPrefs.silenceSeconds = Math.min(30, Math.max(0, stored.silenceSeconds));
  if (typeof stored.wakePhrase === 'string') listenPrefs.wakePhrase = stored.wakePhrase.slice(0, 60);
  if (stored.engine === 'host' || stored.engine === 'browser') listenPrefs.engine = stored.engine;
} catch {
  /* sin preferencias guardadas o ilegibles: valores por defecto */
}

/** Guarda las preferencias actuales. */
export function saveListenPrefs() {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify($state.snapshot(listenPrefs)));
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

/** Lo mínimo que se usa de `SpeechRecognition` (Web Speech API; en algunos navegadores con prefijo). */
interface Recognition {
  continuous: boolean;
  interimResults: boolean;
  lang: string;
  onresult: ((event: { results: ArrayLike<ArrayLike<{ transcript: string }>> }) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}

function recognitionConstructor(): (new () => Recognition) | undefined {
  const w = window as unknown as { SpeechRecognition?: new () => Recognition; webkitSpeechRecognition?: new () => Recognition };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition;
}

export type ListenMode = 'off' | 'dictate' | 'wake';

/** Lo que el panel le entrega a la escucha para conectarla con el chat. */
export interface ListenHooks {
  /** Empieza un mensaje dictado: el panel recuerda lo que ya hubiera escrito. */
  begin(): void;
  /** Texto entendido hasta ahora del mensaje en curso (reemplaza al anterior). */
  text(value: string): void;
  /** Mensaje completo listo para enviar. */
  send(value: string): void;
  /** Código de error estable (`mic_denied`, `unavailable`…). La escucha se detiene. */
  error(code: string): void;
  /** `true` mientras la app habla o responde: no se escucha para no oírse a sí misma. */
  busy(): boolean;
  /** Idioma BCP 47 para la Web Speech API (por ejemplo `es-AR`). */
  language?(): string;
}

const LEVEL = 0.02;
const POLL_MS = 100;
const PARTIAL_EVERY_MS = 2500;
const WAKE_SILENCE_MS = 900;
const IDLE_RESTART_MS = 6000;
const DICTATE_IDLE_MS = 12000;

/**
 * Escucha del micrófono con transcripción en vivo, escucha activa por frase y
 * envío por silencio. Qué motor reconoce lo decide el host (`voice_transcribe`);
 * acá solo se captura audio, se detecta voz por volumen y se parte en tramos.
 *
 * Con un motor de nube, la escucha activa envía a ese motor todo lo que se
 * hable mientras esté encendida: conviene un motor local.
 */
export class Listener {
  mode = $state<ListenMode>('off');
  /** Lo que se ve en pantalla: esperando la frase, oyendo, dictando o transcribiendo. */
  status = $state<'off' | 'wake' | 'dictating' | 'hearing' | 'transcribing'>('off');

  #hooks?: ListenHooks;
  #stream?: MediaStream;
  #context?: AudioContext;
  #analyser?: AnalyserNode;
  #timer?: ReturnType<typeof setInterval>;
  #recorder?: MediaRecorder;
  #chunks: Blob[] = [];
  #segmentStart = 0;
  #lastVoice = 0;
  #heard = false;
  #lastPartial = 0;
  #base = '';
  #fromWake = false;
  #busy = false;
  #generation = 0;
  /** Reconocimiento del navegador (Web Speech API) en lugar del motor del host. */
  #browser = false;
  #rec?: Recognition;
  #sessionText = '';
  /** Si el dictado empezó con la frase, se la quita del texto de la sesión actual. */
  #strip = false;

  /** `true` si hay algo escuchando (en cualquier modo). */
  get active() {
    return this.mode !== 'off';
  }

  /** Empieza a dictar ahora (botón del micrófono). Con la escucha activa encendida, salta la frase. */
  async dictate(hooks: ListenHooks) {
    if (this.mode === 'dictate') return;
    if (this.mode === 'wake') {
      this.#beginDictation('', true);
      if (this.#browser) {
        // Se dicta ya, sin frase: sesión nueva y sin recortar nada del texto.
        this.#strip = false;
        this.#startRecognition();
      }
      return;
    }
    if (!(await this.#open(hooks))) return;
    this.#fromWake = false;
    this.#beginDictation('', false);
  }

  /** Enciende la escucha activa: espera la frase configurada para abrir un mensaje. */
  async listen(hooks: ListenHooks) {
    if (this.mode !== 'off' || !listenPrefs.wakePhrase.trim()) return;
    if (!(await this.#open(hooks))) return;
    this.#enterWake();
  }

  /** Termina el dictado en curso y deja el texto en el campo, sin enviarlo. La escucha activa sigue. */
  async finishDictation() {
    if (this.mode === 'dictate') await this.#finish(false);
  }

  /** Apaga todo: micrófono, grabación y temporizadores. */
  stop() {
    this.#generation++;
    if (this.#timer) clearInterval(this.#timer);
    this.#timer = undefined;
    const recorder = this.#recorder;
    this.#recorder = undefined;
    if (recorder && recorder.state !== 'inactive') {
      recorder.onstop = null;
      try { recorder.stop(); } catch { /* ya detenido */ }
    }
    this.#stopRecognition();
    this.#stream?.getTracks().forEach((track) => track.stop());
    void this.#context?.close().catch(() => {});
    this.#stream = this.#context = this.#analyser = undefined;
    this.#chunks = [];
    this.#base = '';
    this.#sessionText = '';
    this.#busy = false;
    this.mode = 'off';
    this.status = 'off';
  }

  async #open(hooks: ListenHooks): Promise<boolean> {
    this.#hooks = hooks;
    this.#browser = listenPrefs.engine === 'browser';
    if (this.#browser) {
      if (!this.#startRecognition()) {
        hooks.error('speech_unavailable');
        return false;
      }
      this.#timer = setInterval(() => void this.#tick(), POLL_MS);
      return true;
    }
    try {
      this.#stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      this.#context = new AudioContext();
      this.#analyser = this.#context.createAnalyser();
      this.#analyser.fftSize = 1024;
      this.#context.createMediaStreamSource(this.#stream).connect(this.#analyser);
      this.#timer = setInterval(() => void this.#tick(), POLL_MS);
      return true;
    } catch {
      this.stop();
      hooks.error('mic_denied');
      return false;
    }
  }

  #enterWake() {
    this.mode = 'wake';
    this.status = 'wake';
    this.#base = '';
    this.#newSegment();
  }

  #beginDictation(initial: string, fromWake: boolean) {
    this.#fromWake = fromWake;
    this.#strip = fromWake && this.#browser;
    this.#hooks?.begin();
    this.mode = 'dictate';
    this.status = 'dictating';
    this.#base = initial;
    if (initial) this.#hooks?.text(initial);
    this.#newSegment();
  }

  #newSegment() {
    if (this.#browser) {
      this.#segmentStart = this.#lastVoice = Date.now();
      this.#heard = false;
      return;
    }
    const stream = this.#stream;
    if (!stream) return;
    const previous = this.#recorder;
    if (previous && previous.state !== 'inactive') {
      previous.onstop = null;
      try { previous.stop(); } catch { /* ya detenido */ }
    }
    this.#chunks = [];
    const recorder = new MediaRecorder(stream);
    recorder.ondataavailable = (event) => { if (event.data.size) this.#chunks.push(event.data); };
    recorder.start(250);
    this.#recorder = recorder;
    this.#segmentStart = this.#lastVoice = this.#lastPartial = Date.now();
    this.#heard = false;
  }

  /** Detiene el tramo y devuelve su audio completo. */
  async #closeSegment(): Promise<Blob | undefined> {
    const recorder = this.#recorder;
    if (!recorder) return undefined;
    if (recorder.state !== 'inactive') {
      const stopped = new Promise<void>((resolve) => { recorder.onstop = () => resolve(); });
      recorder.stop();
      await stopped;
    }
    return this.#chunks.length ? new Blob(this.#chunks, { type: recorder.mimeType || 'audio/webm' }) : undefined;
  }

  async #transcribe(blob: Blob): Promise<string> {
    const wav = await toWav16k(blob);
    return (await invoke<string>('voice_transcribe', { mime: wav.type, data: await toBase64(wav) })).trim();
  }

  #level(): number {
    const analyser = this.#analyser;
    if (!analyser) return 0;
    const samples = new Float32Array(analyser.fftSize);
    analyser.getFloatTimeDomainData(samples);
    return Math.sqrt(samples.reduce((sum, v) => sum + v * v, 0) / samples.length);
  }

  async #tick() {
    if (this.mode === 'off' || this.#busy) return;
    const now = Date.now();
    if (this.#browser) return this.#tickBrowser(now);
    if (this.#hooks?.busy()) {
      // La app habla o responde: lo que suene es ella. Se descarta y se sigue esperando.
      if (this.mode === 'wake') this.#newSegment();
      return;
    }
    if (this.#level() > LEVEL) {
      this.#lastVoice = now;
      if (!this.#heard) this.#heard = true;
      if (this.mode === 'wake') this.status = 'hearing';
    }
    if (this.mode === 'wake') return this.#tickWake(now);
    return this.#tickDictate(now);
  }

  async #tickWake(now: number) {
    if (!this.#heard) {
      if (now - this.#segmentStart > IDLE_RESTART_MS) this.#newSegment();
      return;
    }
    if (now - this.#lastVoice < WAKE_SILENCE_MS) return;
    this.#busy = true;
    const generation = this.#generation;
    try {
      this.status = 'transcribing';
      const audio = await this.#closeSegment();
      const text = audio ? await this.#transcribe(audio) : '';
      if (generation !== this.#generation) return;
      const rest = afterWakePhrase(text, listenPrefs.wakePhrase);
      if (rest === null) {
        this.status = 'wake';
        this.#newSegment();
      } else {
        this.#beginDictation(rest, true);
      }
    } catch (code) {
      this.#fail(code, generation);
    } finally {
      if (generation === this.#generation) this.#busy = false;
    }
  }

  async #tickDictate(now: number) {
    const silence = listenPrefs.silenceSeconds * 1000;
    const hasText = this.#heard || this.#base !== '';
    if (silence > 0 && hasText && now - this.#lastVoice > silence) {
      await this.#finish(true);
      return;
    }
    if (this.#fromWake && !hasText && now - this.#segmentStart > DICTATE_IDLE_MS) {
      this.#enterWake();
      return;
    }
    if (listenPrefs.live && this.#heard && now - this.#lastPartial > PARTIAL_EVERY_MS) {
      this.#lastPartial = now;
      const generation = this.#generation;
      const chunks = this.#chunks.slice();
      const type = this.#recorder?.mimeType || 'audio/webm';
      this.#busy = true;
      try {
        const text = await this.#transcribe(new Blob(chunks, { type }));
        if (generation === this.#generation && this.mode === 'dictate') this.#hooks?.text(join(this.#base, text));
      } catch (code) {
        // Un parcial puede fallar con el audio cortado a mitad; el error real aparece al terminar.
        if (typeof code === 'string' && code !== 'unavailable') this.#fail(code, generation);
      } finally {
        if (generation === this.#generation) this.#busy = false;
      }
    }
  }

  // ---- Web Speech API ---------------------------------------------------------------------

  /** Texto del mensaje en curso según la sesión de reconocimiento actual. */
  #spoken(): string {
    if (!this.#strip) return this.#sessionText.trim();
    return afterWakePhrase(this.#sessionText, listenPrefs.wakePhrase) ?? '';
  }

  /** Arranca (o rearranca) el reconocimiento del navegador. `false` si no existe en esta ventana. */
  #startRecognition(): boolean {
    const Ctor = recognitionConstructor();
    if (!Ctor) return false;
    this.#stopRecognition();
    const rec = new Ctor();
    rec.continuous = true;
    rec.interimResults = true;
    rec.lang = this.#hooks?.language?.() || navigator.language || 'es-AR';
    this.#sessionText = '';
    rec.onresult = (event) => {
      if (this.#rec !== rec || this.#hooks?.busy()) return;
      this.#sessionText = Array.from(event.results, (result) => result[0]?.transcript ?? '').join(' ').replace(/\s+/g, ' ').trim();
      this.#lastVoice = Date.now();
      this.#heard = true;
      if (this.mode === 'wake') {
        this.status = 'hearing';
        if (afterWakePhrase(this.#sessionText, listenPrefs.wakePhrase) !== null) this.#beginDictation('', true);
      }
      if (this.mode === 'dictate' && listenPrefs.live) this.#hooks?.text(join(this.#base, this.#spoken()));
    };
    rec.onerror = (event) => {
      if (event.error === 'no-speech' || event.error === 'aborted') return;
      this.#fail(event.error === 'not-allowed' ? 'mic_denied' : 'speech_unavailable', this.#generation);
    };
    rec.onend = () => {
      // El navegador corta la sesión cada tanto: lo dictado se guarda y se vuelve a abrir.
      if (this.#rec !== rec || this.mode === 'off') return;
      if (this.mode === 'dictate') {
        this.#base = join(this.#base, this.#spoken());
        this.#strip = false;
      }
      this.#sessionText = '';
      try { rec.start(); } catch { this.#fail('speech_unavailable', this.#generation); }
    };
    this.#rec = rec;
    try {
      rec.start();
    } catch {
      this.#rec = undefined;
      return false;
    }
    return true;
  }

  #stopRecognition() {
    const rec = this.#rec;
    this.#rec = undefined;
    if (!rec) return;
    rec.onresult = rec.onerror = rec.onend = null;
    try { rec.abort(); } catch { /* ya detenido */ }
  }

  async #tickBrowser(now: number) {
    if (this.#hooks?.busy()) {
      if (this.mode === 'wake') this.#sessionText = '';
      return;
    }
    if (this.mode !== 'dictate') return;
    const silence = listenPrefs.silenceSeconds * 1000;
    const hasText = this.#base !== '' || this.#spoken() !== '';
    if (silence > 0 && hasText && now - this.#lastVoice > silence) {
      this.#finishBrowser(true);
    } else if (this.#fromWake && !hasText && now - this.#segmentStart > DICTATE_IDLE_MS) {
      this.#startRecognition();
      this.#enterWake();
    }
  }

  /** Cierra el mensaje dictado con el reconocimiento del navegador. */
  #finishBrowser(send: boolean) {
    const full = join(this.#base, this.#spoken());
    this.#hooks?.text(full);
    if (send && full.trim()) this.#hooks?.send(full);
    if (this.#fromWake) {
      // Sesión nueva: lo dicho hasta acá no debe volver a disparar la frase.
      this.#startRecognition();
      this.#enterWake();
    } else {
      this.stop();
    }
  }

  /** Cierra el mensaje: transcribe el tramo final, lo deja en el campo y, si `send`, lo envía. */
  async #finish(send: boolean) {
    if (this.#browser) {
      if (this.mode === 'dictate') this.#finishBrowser(send);
      return;
    }
    if (this.#busy && !send) {
      // Un parcial en curso: se espera a que termine para no pisarlo.
      while (this.#busy) await new Promise((resolve) => setTimeout(resolve, 50));
    }
    if (this.mode !== 'dictate') return;
    this.#busy = true;
    const generation = this.#generation;
    try {
      this.status = 'transcribing';
      const audio = await this.#closeSegment();
      const text = audio && this.#heard ? await this.#transcribe(audio) : '';
      if (generation !== this.#generation) return;
      const full = join(this.#base, text);
      this.#hooks?.text(full);
      if (send && full.trim()) this.#hooks?.send(full);
      if (this.#fromWake) this.#enterWake();
      else this.stop();
    } catch (code) {
      this.#fail(code, generation);
    } finally {
      if (generation === this.#generation) this.#busy = false;
    }
  }

  #fail(code: unknown, generation: number) {
    if (generation !== this.#generation) return;
    const hooks = this.#hooks;
    this.stop();
    hooks?.error(typeof code === 'string' ? code : 'unavailable');
  }
}

function join(base: string, text: string): string {
  return [base, text].map((part) => part.trim()).filter(Boolean).join(' ');
}

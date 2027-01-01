import { invoke } from '@tauri-apps/api/core';
import { every } from '../shared/ticker';
import { toBase64 } from './voice.svelte';
import { toWav16k } from './wav';

/** Id del motor de voz a texto que corre en el navegador (el host lo lista junto con los demás). */
export const WEB_SPEECH = 'web-speech';

/** Lo que un reconocedor le comunica a quien lo usa. */
export interface RecognizerEvents {
  /** Texto reconocido de toda la sesión hasta ahora; reemplaza al anterior. */
  text(session: string): void;
  /** Se oyó voz: sirve para medir silencios. */
  voice(): void;
  /** Código de error estable (`mic_denied`, `speech_unavailable`, `unavailable`…). Ya no sigue escuchando. */
  error(code: string): void;
  /** `true` mientras la app habla o responde: lo que suene es ella y se descarta. */
  busy(): boolean;
  /** `true` si, estando ocupada, la app deja que la voz de la persona la haga callar. */
  interruptible?(): boolean;
  /** Se oyó a la persona encima de la app: hay que callarse. Lo grabado se conserva. */
  interrupt?(): void;
  /** Idioma BCP 47 (por ejemplo `es-AR`). */
  language(): string;
  /** `true` si conviene dar texto parcial mientras se habla. */
  live(): boolean;
}

/**
 * Puerto de voz a texto del panel. Todos los motores —los del host (OpenAI, Gemini,
 * whisper.cpp, faster-whisper…) y los del navegador (Web Speech API)— lo cumplen, así
 * que quien dicta o escucha no sabe cuál usa y se pueden intercambiar.
 *
 * Una sesión es el texto desde el último `reset()`.
 */
export interface SpeechRecognizer {
  /** Abre el micrófono y empieza una sesión. `false` si no se pudo (el error ya se informó). */
  start(events: RecognizerEvents): Promise<boolean>;
  /** Descarta la sesión actual y empieza otra sin cerrar el micrófono. */
  reset(): void;
  /** Termina la sesión y devuelve su texto final (vacío si no se entendió nada). */
  finish(): Promise<string>;
  /** Libera micrófono y temporizadores. */
  stop(): void;
}

/** Fábrica según el id del motor elegido en Ajustes › Voz. */
export function createRecognizer(engine: string): SpeechRecognizer {
  return engine === WEB_SPEECH ? new BrowserRecognizer() : new HostRecognizer();
}

function join(a: string, b: string): string {
  return [a, b].map((part) => part.trim()).filter(Boolean).join(' ');
}

// ---- Motores del host ------------------------------------------------------------------------

const LEVEL = 0.02;
const POLL_MS = 100;
const PARTIAL_EVERY_MS = 2500;
const UTTERANCE_END_MS = 900;
/** Voz sostenida que interrumpe: menos que esto es una tos, una tecla o un golpe. */
const INTERRUPT_MS = 300;
/** Pausa dentro de una palabra que no corta la voz sostenida. */
const GAP_MS = 200;
/** Audio previo que se guarda para no perder la primera palabra al interrumpir. */
const PREROLL_MS = 600;

/**
 * Cualquier motor registrado en el host: graba con el micrófono, detecta voz por
 * volumen y le pide la transcripción al motor configurado (`voice_transcribe`).
 * Da texto al terminar cada frase y, con `live()`, también mientras se habla.
 */
export class HostRecognizer implements SpeechRecognizer {
  #events?: RecognizerEvents;
  #stream?: MediaStream;
  #context?: AudioContext;
  #analyser?: AnalyserNode;
  #stopTimer?: () => void;
  #recorder?: MediaRecorder;
  #chunks: Blob[] = [];
  #lastVoice = 0;
  #lastTranscribed = 0;
  #heard = false;
  #dirty = false;
  /** Desde cuándo se oye voz encima de la app (0 = no se oye) y cuándo se oyó por última vez. */
  #overSince = 0;
  #overLast = 0;
  #resetAt = 0;
  #inflight?: Promise<void>;
  #generation = 0;

  async start(events: RecognizerEvents): Promise<boolean> {
    this.#events = events;
    try {
      this.#stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
      // `ended` llega si se desconecta el micrófono, no al cerrarlo nosotros.
      this.#stream.getAudioTracks()[0]?.addEventListener('ended', () => { if (this.#stream) events.error('mic_lost'); });
      this.#context = new AudioContext();
      this.#analyser = this.#context.createAnalyser();
      this.#analyser.fftSize = 1024;
      this.#context.createMediaStreamSource(this.#stream).connect(this.#analyser);
      this.#stopTimer = every(POLL_MS, () => this.#tick());
      this.reset();
      return true;
    } catch (failure) {
      this.stop();
      events.error(failure instanceof DOMException && failure.name !== 'NotAllowedError' ? 'mic_lost' : 'mic_denied');
      return false;
    }
  }

  reset() {
    this.#generation++;
    const previous = this.#recorder;
    if (previous && previous.state !== 'inactive') {
      previous.onstop = null;
      try { previous.stop(); } catch { /* ya detenido */ }
    }
    this.#chunks = [];
    this.#heard = this.#dirty = false;
    this.#lastVoice = this.#lastTranscribed = this.#resetAt = Date.now();
    this.#overSince = 0;
    const stream = this.#stream;
    if (!stream) return;
    const recorder = new MediaRecorder(stream);
    recorder.ondataavailable = (event) => { if (event.data.size) this.#chunks.push(event.data); };
    recorder.start(250);
    this.#recorder = recorder;
  }

  async finish(): Promise<string> {
    await this.#inflight;
    const recorder = this.#recorder;
    if (!recorder) return '';
    if (recorder.state !== 'inactive') {
      const stopped = new Promise<void>((resolve) => { recorder.onstop = () => resolve(); });
      recorder.stop();
      await stopped;
    }
    const audio = this.#chunks.length ? new Blob(this.#chunks, { type: recorder.mimeType || 'audio/webm' }) : undefined;
    return audio && this.#heard ? await this.#transcribe(audio) : '';
  }

  stop() {
    this.#generation++;
    this.#stopTimer?.();
    this.#stopTimer = undefined;
    const recorder = this.#recorder;
    this.#recorder = undefined;
    if (recorder && recorder.state !== 'inactive') {
      recorder.onstop = null;
      try { recorder.stop(); } catch { /* ya detenido */ }
    }
    this.#stream?.getTracks().forEach((track) => track.stop());
    void this.#context?.close().catch(() => {});
    this.#stream = this.#context = this.#analyser = undefined;
    this.#chunks = [];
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

  #tick() {
    const events = this.#events;
    if (!events || !this.#recorder) return;
    const now = Date.now();
    if (events.busy()) {
      if (!events.interruptible?.()) return this.reset();
      if (this.#level() > LEVEL) {
        this.#overSince ||= now;
        this.#overLast = now;
        if (now - this.#overSince < INTERRUPT_MS) return;
        events.interrupt?.();
        this.#overSince = 0;
        this.#lastVoice = now;
        this.#heard = this.#dirty = true;
        events.voice();
      } else if (now - this.#overLast > GAP_MS) {
        this.#overSince = 0;
        // En silencio se empieza de cero seguido: queda poco audio antes de la primera palabra.
        if (now - this.#resetAt > PREROLL_MS) this.reset();
      }
      return;
    }
    if (this.#level() > LEVEL) {
      this.#lastVoice = now;
      this.#heard = this.#dirty = true;
      events.voice();
    }
    if (this.#inflight || !this.#heard || !this.#dirty) return;
    const ended = now - this.#lastVoice > UTTERANCE_END_MS;
    const partial = events.live() && now - this.#lastTranscribed > PARTIAL_EVERY_MS;
    if (ended || partial) this.#inflight = this.#transcribeSoFar();
  }

  /** Transcribe todo lo grabado en la sesión y entrega el texto si la sesión no cambió. */
  async #transcribeSoFar() {
    const generation = this.#generation;
    const type = this.#recorder?.mimeType || 'audio/webm';
    const audio = new Blob(this.#chunks.slice(), { type });
    this.#dirty = false;
    this.#lastTranscribed = Date.now();
    try {
      const text = await this.#transcribe(audio);
      if (generation === this.#generation) this.#events?.text(text);
    } catch (code) {
      // Un parcial puede fallar con el audio cortado a mitad; el error real aparece al terminar.
      if (generation === this.#generation && typeof code === 'string' && code !== 'unavailable') this.#events?.error(code);
    } finally {
      this.#inflight = undefined;
    }
  }
}

// ---- Web Speech API --------------------------------------------------------------------------

/** Lo mínimo que se usa de `SpeechRecognition` (en algunos navegadores con prefijo). */
interface NativeRecognition {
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

function nativeConstructor(): (new () => NativeRecognition) | undefined {
  const w = window as unknown as { SpeechRecognition?: new () => NativeRecognition; webkitSpeechRecognition?: new () => NativeRecognition };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition;
}

/** Esperas (ms) antes de reabrir tras cortes de red seguidos; agotadas, se informa el fallo. */
const CUT_RETRY_MS = [250, 500, 900];
/** Una sesión que duró al menos esto (ms) funcionaba: su corte no cuenta como seguido del anterior. */
const HEALTHY_MS = 5000;

/**
 * Web Speech API del navegador. Da texto parcial al instante. El navegador corta la
 * sesión cada tanto: se la reabre sola y lo ya reconocido se conserva. Depende de que la
 * ventana la ofrezca y usa el servicio de voz del navegador.
 */
export class BrowserRecognizer implements SpeechRecognizer {
  #events?: RecognizerEvents;
  #rec?: NativeRecognition;
  /** Lo reconocido en sesiones del navegador ya cerradas dentro de esta sesión nuestra. */
  #carry = '';
  #current = '';
  /** Cortes de red seguidos y cuándo empezó la sesión en curso del navegador. */
  #cuts = 0;
  #openedAt = 0;

  async start(events: RecognizerEvents): Promise<boolean> {
    this.#events = events;
    if (!this.#open()) {
      events.error('speech_unavailable');
      return false;
    }
    return true;
  }

  reset() {
    this.#carry = this.#current = '';
    if (this.#events) this.#open();
  }

  async finish(): Promise<string> {
    const rec = this.#rec;
    if (rec) {
      const ended = new Promise<void>((resolve) => {
        const previous = rec.onend;
        rec.onend = () => { rec.onend = previous; resolve(); };
        setTimeout(resolve, 1500);
      });
      this.#rec = undefined; // que `onend` no la reabra
      try { rec.stop(); } catch { /* ya detenida */ }
      await ended;
      rec.onresult = rec.onerror = rec.onend = null;
    }
    return this.#session();
  }

  stop() {
    this.#close();
    this.#events = undefined;
    this.#carry = this.#current = '';
  }

  #session(): string {
    return join(this.#carry, this.#current);
  }

  #close() {
    const rec = this.#rec;
    this.#rec = undefined;
    if (!rec) return;
    rec.onresult = rec.onerror = rec.onend = null;
    try { rec.abort(); } catch { /* ya detenida */ }
  }

  /** Abre una sesión del navegador (cerrando la anterior). `false` si no existe en esta ventana. */
  #open(): boolean {
    const Ctor = nativeConstructor();
    const events = this.#events;
    if (!Ctor || !events) return false;
    this.#close();
    const rec = new Ctor();
    rec.continuous = true;
    rec.interimResults = true;
    rec.lang = events.language() || navigator.language || 'es-AR';
    this.#current = '';
    rec.onresult = (event) => {
      if (this.#rec !== rec || events.busy()) return;
      const heard = Array.from(event.results, (result) => result[0]?.transcript ?? '').join(' ').replace(/\s+/g, ' ').trim();
      this.#cuts = 0;
      // El servicio manda resultados vacíos o repetidos: no son voz.
      if (heard === this.#current) return;
      this.#current = heard;
      events.voice();
      events.text(this.#session());
    };
    rec.onerror = (event) => {
      // Silencio, corte o fallas pasajeras: el navegador cierra la sesión y `onend` la reabre.
      if (['no-speech', 'aborted', 'audio-capture'].includes(event.error)) return;
      if (event.error === 'network') {
        this.#cuts = Date.now() - this.#openedAt >= HEALTHY_MS ? 1 : this.#cuts + 1;
        if (this.#cuts <= CUT_RETRY_MS.length) return;
        this.#cuts = 0;
      }
      console.warn(`web speech: ${event.error}`);
      events.error(event.error === 'not-allowed' ? 'mic_denied' : 'speech_unavailable');
    };
    rec.onend = () => {
      if (this.#rec !== rec) return;
      this.#carry = this.#session();
      this.#current = '';
      // Reabrir justo al cerrar a veces falla una vez: se reintenta antes de rendirse.
      const reopen = (attempt: number) => {
        if (this.#rec !== rec) return;
        try {
          this.#openedAt = Date.now();
          rec.start();
          // Durante el corte no se oía: el silencio que envía el mensaje se cuenta desde acá.
          if (this.#cuts && this.#carry) events.voice();
        } catch {
          if (attempt >= 4) events.error('speech_unavailable');
          else setTimeout(() => reopen(attempt + 1), 250);
        }
      };
      if (!this.#cuts) return reopen(0);
      if (this.#carry) events.voice();
      setTimeout(() => reopen(0), CUT_RETRY_MS[this.#cuts - 1]);
    };
    this.#rec = rec;
    try {
      this.#openedAt = Date.now();
      rec.start();
    } catch {
      this.#rec = undefined;
      return false;
    }
    return true;
  }
}

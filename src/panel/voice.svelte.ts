import { invoke } from '@tauri-apps/api/core';
import type { VoiceConfigView, VoiceSpeech } from '../shared/ipc.generated';
import { blocksAsText } from '../shared/questions';
import { every } from '../shared/ticker';

/** Tope de texto por síntesis (`MAX_SPEECH_CHARS` de boetos-voice): lo que pase no se lee. */
const MAX_SPEECH_CHARS = 4000;

/**
 * Quita lo que no se lee bien en voz alta: bloques de código, enlaces y marcas de Markdown.
 * Un bloque de preguntas se lee como sus preguntas, nunca como JSON.
 */
export function speakable(markdown: string): string {
  return blocksAsText(markdown)
    // Las notas de herramientas («> ⚙ …») no son parte de lo que dice el agente.
    .replace(/^> \u2699.*$/gm, ' ')
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*_#>~|]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Abreviaturas tras cuyo punto la frase sigue. */
const ABBREVIATION = /(?:^|\s)(?:sr|sra|srta|dr|dra|lic|ing|prof|ej|aprox|núm|pág|etc\.\s?ej|mr|mrs|ms|vs|e\.g|i\.e|p\.ej)\.\s*$/i;

/**
 * Frases que ya se pueden leer de una respuesta. Con `done` en falso (sigue llegando) se omiten la
 * última, que puede estar a medias, y lo que quede dentro de un bloque sin cerrar.
 */
export function speechSentences(markdown: string, done: boolean): string[] {
  const fences = markdown.split('```').length - 1;
  const closed = !done && fences % 2 ? markdown.slice(0, markdown.lastIndexOf('```')) : markdown;
  const text = speakable(closed).slice(0, MAX_SPEECH_CHARS);
  const out: string[] = [];
  let pending = '';
  for (const { segment } of new Intl.Segmenter('es', { granularity: 'sentence' }).segment(text)) {
    pending += segment;
    if (ABBREVIATION.test(pending)) continue;
    if (pending.trim()) out.push(pending.trim());
    pending = '';
  }
  if (pending.trim()) out.push(pending.trim());
  if (!done) out.pop();
  return out;
}

/** Convierte bytes a base64 por tramos, para no reventar la pila con audios largos. */
export async function toBase64(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

/**
 * Voz del panel: graba con el micrófono, pide la transcripción al motor
 * configurado en el host y reproduce la síntesis. Qué motor reconoce o habla
 * lo decide el host; esta clase solo captura y reproduce audio.
 */
export class VoiceController {
  view = $state<VoiceConfigView>();
  speaking = $state(false);
  /** Mensaje que se está leyendo en voz alta (para marcar su botón), si lo hay. */
  speakingId = $state<string>();
  /** Código de error estable (`mic_denied`, `auth_required`…) o vacío. */
  error = $state('');

  #audio?: HTMLAudioElement;
  #url?: string;
  /** Cambia con cada pedido o corte: lo que responda tarde un pedido anterior se ignora. */
  #generation = 0;
  #stopWatch?: () => void;

  /** Carga la configuración vigente; un fallo deja la voz sin configurar. */
  async load() {
    try {
      this.view = await invoke<VoiceConfigView>('voice_get_config');
    } catch (code) {
      this.error = String(code);
    }
  }

  /** Frases esperando turno, cuántas se encolaron y si ya no llegan más. */
  #queue: string[] = [];
  #queued = 0;
  #closed = false;
  #playing = false;
  /** Pedido en curso (`id` o clave de una respuesta que llega) y el último que se hizo callar. */
  #key?: string;
  #muted?: string;
  /** Lo ya dicho entero y el tramo que suena, con desde cuándo y cuánto se estima que dura (ms). */
  #said = '';
  #chunk = '';
  #since = 0;
  #estimate = 0;

  /** Dice `text` en voz alta; un pedido nuevo corta el anterior. */
  async speak(text: string, id?: string) {
    this.stopSpeaking();
    this.#muted = undefined;
    await this.follow(id ?? 'text', text, true, id);
  }

  /**
   * Lee una respuesta a medida que llega: `text` es todo lo recibido y `done` dice si terminó. Lo ya
   * encolado no se repite, y una respuesta que se hizo callar no vuelve a sonar. `id` marca el
   * mensaje que se está leyendo.
   */
  async follow(key: string, text: string, done: boolean, id?: string) {
    if (key === this.#muted) return;
    const sentences = speechSentences(text, done);
    if (key !== this.#key) {
      if (!sentences.length) return;
      this.#drop();
      this.#key = key;
      this.error = '';
    }
    this.speakingId = id;
    this.#queue.push(...sentences.slice(this.#queued));
    this.#queued = Math.max(this.#queued, sentences.length);
    this.#closed = done;
    await this.#pump();
  }

  /** Aproximadamente, lo último que se llegó a decir: para contarle al agente dónde lo cortaron. */
  heard(): string {
    const part = this.#audio?.duration ? this.#audio.currentTime / this.#audio.duration : this.#estimate ? (Date.now() - this.#since) / this.#estimate : 0;
    const all = `${this.#said} ${this.#chunk.slice(0, Math.round(this.#chunk.length * Math.min(1, part || 0)))}`.trim();
    return all.length > 90 ? all.slice(-90).replace(/^\S*\s/, '') : all;
  }

  async #pump() {
    if (this.#playing) return;
    if (!this.#queue.length) {
      if (this.#closed) this.#release();
      return;
    }
    const chunk = this.#queue.splice(0).join(' ');
    const generation = this.#generation;
    this.#playing = true;
    this.speaking = true;
    this.#chunk = chunk;
    this.#estimate = 400 + chunk.length * 70;
    this.#since = Date.now();
    try {
      const speech = await invoke<VoiceSpeech>('voice_speak', { text: chunk });
      if (generation !== this.#generation) return;
      this.#since = Date.now();
      if (speech.kind === 'audio') {
        const bytes = Uint8Array.from(atob(speech.data), (c) => c.charCodeAt(0));
        this.#url = URL.createObjectURL(new Blob([bytes], { type: speech.mime }));
        const audio = new Audio(this.#url);
        audio.onended = audio.onerror = () => this.#next(generation);
        this.#audio = audio;
        await audio.play();
      } else {
        this.#watchNative(this.#estimate, generation);
      }
    } catch (code) {
      if (generation !== this.#generation) return;
      this.error = typeof code === 'string' ? code : 'unavailable';
      this.#release();
    }
  }

  /** Terminó de sonar un tramo: sigue el que haya, o espera más texto. */
  #next(generation: number) {
    if (generation !== this.#generation || !this.#playing) return;
    this.#stopWatch?.();
    this.#stopWatch = undefined;
    if (this.#url) URL.revokeObjectURL(this.#url);
    this.#url = this.#audio = undefined;
    this.#said = `${this.#said} ${this.#chunk}`.trim();
    this.#chunk = '';
    this.#playing = false;
    void this.#pump();
  }

  /**
   * La voz del sistema habla sola: se le pregunta al host hasta que termina, para que la escucha
   * activa no dicte a la propia app. `estimate` (ms) se usa si el motor no lo sabe y, con holgura,
   * como tope por si nunca avisa que terminó.
   */
  #watchNative(estimate: number, generation: number) {
    const started = Date.now();
    let asking = false;
    const stop = every(300, () => {
      if (asking) return;
      asking = true;
      void invoke<boolean | null>('voice_speaking').catch(() => null).then((on) => {
        asking = false;
        if (this.#stopWatch !== stop) return;
        const elapsed = Date.now() - started;
        if (typeof on === 'boolean' ? !on || elapsed > estimate * 4 + 10_000 : elapsed > estimate) this.#next(generation);
      });
    });
    this.#stopWatch = stop;
  }

  /** Corta la voz que está sonando, venga de la nube o del sistema, y lo que faltara leer. */
  stopSpeaking() {
    this.#muted = this.#key;
    this.#drop();
  }

  #drop() {
    this.#audio?.pause();
    this.#release();
    void invoke('voice_stop').catch(() => {});
  }

  #release() {
    this.#generation++;
    this.#stopWatch?.();
    this.#stopWatch = undefined;
    this.#audio = undefined;
    if (this.#url) URL.revokeObjectURL(this.#url);
    this.#url = undefined;
    this.#queue = [];
    this.#queued = 0;
    this.#closed = this.#playing = false;
    this.#key = undefined;
    this.#said = this.#chunk = '';
    this.speaking = false;
    this.speakingId = undefined;
  }
}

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
  /** Mensaje que se est� leyendo en voz alta (para marcar su bot�n), si lo hay. */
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

  /** Dice `text` en voz alta; un pedido nuevo corta el anterior. */
  async speak(text: string, id?: string) {
    const clean = speakable(text).slice(0, MAX_SPEECH_CHARS);
    if (!clean) return;
    this.error = '';
    this.stopSpeaking();
    const generation = this.#generation;
    this.speaking = true;
    this.speakingId = id;
    try {
      const speech = await invoke<VoiceSpeech>('voice_speak', { text: clean });
      if (generation !== this.#generation) return;
      if (speech.kind === 'audio') {
        const bytes = Uint8Array.from(atob(speech.data), (c) => c.charCodeAt(0));
        this.#url = URL.createObjectURL(new Blob([bytes], { type: speech.mime }));
        const audio = new Audio(this.#url);
        audio.onended = audio.onerror = () => { if (generation === this.#generation) this.#release(); };
        this.#audio = audio;
        await audio.play();
      } else {
        this.#watchNative(400 + clean.length * 70);
      }
    } catch (code) {
      if (generation !== this.#generation) return;
      this.error = typeof code === 'string' ? code : 'unavailable';
      this.#release();
    }
  }

  /**
   * La voz del sistema habla sola: se le pregunta al host hasta que termina, para que la escucha
   * activa no dicte a la propia app. `estimate` (ms) se usa si el motor no lo sabe y, con holgura,
   * como tope por si nunca avisa que terminó.
   */
  #watchNative(estimate: number) {
    const started = Date.now();
    let asking = false;
    const stop = every(300, () => {
      if (asking) return;
      asking = true;
      void invoke<boolean | null>('voice_speaking').catch(() => null).then((on) => {
        asking = false;
        if (this.#stopWatch !== stop) return;
        const elapsed = Date.now() - started;
        if (typeof on === 'boolean' ? !on || elapsed > estimate * 4 + 10_000 : elapsed > estimate) this.#release();
      });
    });
    this.#stopWatch = stop;
  }

  /** Corta la voz que esté sonando, venga de la nube o del sistema. */
  stopSpeaking() {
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
    this.speaking = false;
    this.speakingId = undefined;
  }
}

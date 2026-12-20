import { invoke } from '@tauri-apps/api/core';
import type { VoiceConfigView, VoiceSpeech } from '../shared/ipc.generated';
import { blocksAsText } from '../shared/questions';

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
    const clean = speakable(text);
    if (!clean) return;
    this.error = '';
    this.stopSpeaking();
    this.speaking = true;
    this.speakingId = id;
    try {
      const speech = await invoke<VoiceSpeech>('voice_speak', { text: clean });
      if (speech.kind === 'audio') {
        const bytes = Uint8Array.from(atob(speech.data), (c) => c.charCodeAt(0));
        this.#url = URL.createObjectURL(new Blob([bytes], { type: speech.mime }));
        const audio = new Audio(this.#url);
        audio.onended = () => this.#release();
        this.#audio = audio;
        await audio.play();
      } else {
        // La voz del sistema habla sola; se considera activa hasta que se la corte.
        setTimeout(() => { this.speaking = false; this.speakingId = undefined; }, Math.min(60_000, 400 + clean.length * 70));
      }
    } catch (code) {
      this.error = typeof code === 'string' ? code : 'unavailable';
      this.#release();
    }
  }

  /** Corta la voz que esté sonando, venga de la nube o del sistema. */
  stopSpeaking() {
    this.#audio?.pause();
    this.#release();
    void invoke('voice_stop').catch(() => {});
  }

  #release() {
    this.#audio = undefined;
    if (this.#url) URL.revokeObjectURL(this.#url);
    this.#url = undefined;
    this.speaking = false;
    this.speakingId = undefined;
  }
}

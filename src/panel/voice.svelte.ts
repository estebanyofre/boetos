import { invoke } from '@tauri-apps/api/core';
import type { VoiceConfigView, VoiceSpeech } from '../shared/ipc.generated';
import { toWav16k } from './wav';

/** Quita lo que no se lee bien en voz alta: bloques de código, enlaces y marcas de Markdown. */
export function speakable(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*_#>~|]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Convierte bytes a base64 por tramos, para no reventar la pila con audios largos. */
async function toBase64(blob: Blob): Promise<string> {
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
  recording = $state(false);
  transcribing = $state(false);
  speaking = $state(false);
  /** Mensaje que se est� leyendo en voz alta (para marcar su bot�n), si lo hay. */
  speakingId = $state<string>();
  /** Código de error estable (`mic_denied`, `auth_required`…) o vacío. */
  error = $state('');

  #recorder?: MediaRecorder;
  #chunks: Blob[] = [];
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

  /** Empieza a grabar. Falla con `mic_denied` si no hay permiso o micrófono. */
  async startRecording() {
    if (this.recording || this.transcribing) return;
    this.error = '';
    this.stopSpeaking();
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      this.#chunks = [];
      const recorder = new MediaRecorder(stream);
      recorder.ondataavailable = (event) => { if (event.data.size) this.#chunks.push(event.data); };
      recorder.start();
      this.#recorder = recorder;
      this.recording = true;
    } catch {
      this.error = 'mic_denied';
    }
  }

  /** Termina la grabación y devuelve el texto reconocido (vacío si no se entendió nada). */
  async stopRecording(): Promise<string> {
    const recorder = this.#recorder;
    if (!recorder || !this.recording) return '';
    this.recording = false;
    this.transcribing = true;
    try {
      const stopped = new Promise<void>((resolve) => { recorder.onstop = () => resolve(); });
      recorder.stop();
      recorder.stream.getTracks().forEach((track) => track.stop());
      await stopped;
      const recording = new Blob(this.#chunks, { type: recorder.mimeType || 'audio/webm' });
      if (!recording.size) return '';
      // WAV mono de 16 kHz: lo entienden todos los motores, incluido whisper.cpp local.
      const wav = await toWav16k(recording);
      return await invoke<string>('voice_transcribe', { mime: wav.type, data: await toBase64(wav) });
    } catch (code) {
      this.error = typeof code === 'string' ? code : 'unavailable';
      return '';
    } finally {
      this.transcribing = false;
      this.#recorder = undefined;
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

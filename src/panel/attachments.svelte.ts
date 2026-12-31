import { invoke } from '@tauri-apps/api/core';

/** Imágenes por mensaje; el host aplica el mismo tope. */
export const MAX_IMAGES = 4;
/** Lado mayor con el que se envían: alcanza para leer una captura y no encarece el pedido. */
const MAX_SIDE = 2048;
/** Largo en base64 de los 3.750.000 bytes que admite el host. */
const MAX_DATA_CHARS = 5_000_000;

/** Una imagen lista para enviar: `url` para verla, `data` en base64 para el host. */
export type Attachment = { url: string; data: string };
export type Vision = 'yes' | 'no' | 'unknown';
export type AttachError = 'unreadable' | 'tooMany' | 'tooLarge' | 'capture';

/**
 * Vuelve a codificar una imagen: aplica su orientación, la achica si hace falta y descarta los
 * metadatos (el host los vuelve a quitar). `undefined` si ni así entra en el tope.
 */
async function prepare(file: Blob): Promise<Attachment | undefined> {
  const bitmap = await createImageBitmap(file);
  try {
    for (let side = MAX_SIDE; side >= 512; side = Math.floor(side * 0.7)) {
      const scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const context = canvas.getContext('2d');
      if (!context) return;
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      // El texto de una captura se lee mejor en PNG; una foto entra en JPEG.
      for (const type of file.type === 'image/jpeg' ? ['image/jpeg'] : ['image/png', 'image/jpeg']) {
        const url = canvas.toDataURL(type, 0.85);
        const data = url.slice(url.indexOf(',') + 1);
        if (data.length <= MAX_DATA_CHARS) return { url, data };
      }
    }
  } finally {
    bitmap.close();
  }
}

/** Lo que se va a adjuntar al próximo mensaje, y si el modelo del chat admite imágenes. */
export class Attachments {
  items = $state<Attachment[]>([]);
  error = $state<AttachError | ''>('');
  vision = $state<Vision>('unknown');

  async add(files: Iterable<Blob>) {
    this.error = '';
    for (const file of files) {
      if (!file.type.startsWith('image/')) continue;
      if (this.items.length >= MAX_IMAGES) {
        this.error = 'tooMany';
        break;
      }
      try {
        const ready = await prepare(file);
        if (!ready) this.error = 'tooLarge';
        else if (this.items.length < MAX_IMAGES) this.items.push(ready);
      } catch {
        this.error = 'unreadable';
      }
    }
    if (this.items.length) await this.check();
  }

  async check() {
    try { this.vision = await invoke<Vision>('chat_vision'); }
    catch { this.vision = 'unknown'; }
  }

  remove(index: number) {
    this.items.splice(index, 1);
    this.error = '';
  }

  clear() {
    this.items = [];
    this.error = '';
  }
}

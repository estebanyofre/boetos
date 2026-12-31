/**
 * Vuelve a codificar una imagen: aplica su orientación, la achica a `maxSide` píxeles de lado y
 * descarta los metadatos (la PC los vuelve a quitar). `undefined` si ni así su base64 entra en
 * `maxChars`. Falla si no se puede leer como imagen.
 */
export async function prepareImage(file: Blob, maxSide: number, maxChars: number): Promise<{ url: string; data: string } | undefined> {
  const bitmap = await createImageBitmap(file);
  try {
    for (let side = maxSide; side >= 512; side = Math.floor(side * 0.7)) {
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
        if (data.length <= maxChars) return { url, data };
      }
    }
  } finally {
    bitmap.close();
  }
}

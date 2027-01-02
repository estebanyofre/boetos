import { invoke } from '@tauri-apps/api/core';

/** Rectángulo en fracciones (0 a 1) de la captura. */
export type Area = { x: number; y: number; width: number; height: number };

const nextFrame = (video: HTMLVideoElement) =>
  new Promise<void>((done) => {
    // Una fuente quieta puede no mandar otro cuadro: no se espera para siempre.
    const late = setTimeout(done, 500);
    video.requestVideoFrameCallback?.(() => {
      clearTimeout(late);
      done();
    });
  });

/**
 * Una foto de la pantalla o ventana que elija la persona en el selector del sistema. Boetos no
 * sale en ella. `undefined` si cancela.
 */
export async function captureScreen(): Promise<string | undefined> {
  await invoke('set_capture_exclusion', { active: true });
  let stream: MediaStream | undefined;
  try {
    stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
    const video = document.createElement('video');
    video.muted = true;
    video.srcObject = stream;
    await video.play();
    // El primer cuadro puede ser anterior a la exclusión: se toma uno posterior.
    await nextFrame(video);
    await nextFrame(video);
    const canvas = Object.assign(document.createElement('canvas'), { width: video.videoWidth, height: video.videoHeight });
    canvas.getContext('2d')?.drawImage(video, 0, 0);
    return canvas.toDataURL('image/png');
  } catch (failure) {
    if (failure instanceof DOMException && failure.name === 'NotAllowedError') return undefined;
    throw failure;
  } finally {
    for (const track of stream?.getTracks() ?? []) track.stop();
    await invoke('set_capture_exclusion', { active: false });
  }
}

/** La parte `area` de la captura; sin área, toda. */
export async function crop(url: string, area?: Area): Promise<Blob> {
  const image = await createImageBitmap(await (await fetch(url)).blob());
  const part = area ?? { x: 0, y: 0, width: 1, height: 1 };
  const width = Math.max(1, Math.round(part.width * image.width));
  const height = Math.max(1, Math.round(part.height * image.height));
  const canvas = Object.assign(document.createElement('canvas'), { width, height });
  canvas.getContext('2d')?.drawImage(image, part.x * image.width, part.y * image.height, width, height, 0, 0, width, height);
  image.close();
  return new Promise((done, failed) => canvas.toBlob((blob) => (blob ? done(blob) : failed(new Error('capture'))), 'image/png'));
}

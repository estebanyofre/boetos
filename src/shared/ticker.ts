/**
 * Como `setInterval`, pero en un Worker: un navegador puede frenar los temporizadores de una página
 * que considera oculta, y con eso la escucha perdería voz. Es un resguardo: en Windows, con el panel
 * oculto 6 minutos, los de la ventana tampoco se frenaron (TK #80); macOS está sin medir.
 *
 * `ms` es el intervalo en milisegundos. Devuelve la función que lo detiene; quien llama debe usarla,
 * porque cada reloj ocupa un Worker. Si el Worker no se puede crear, usa `setInterval`.
 */
export function every(ms: number, tick: () => void): () => void {
  let stopped = false;
  let worker: Worker | undefined;
  let timer: ReturnType<typeof setInterval> | undefined;
  const fallback = () => {
    worker?.terminate();
    worker = undefined;
    if (!stopped) timer ??= setInterval(tick, ms);
  };
  try {
    worker = new Worker(new URL('./ticker.worker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = () => { if (!stopped) tick(); };
    worker.onerror = fallback;
    worker.postMessage(ms);
  } catch {
    fallback();
  }
  return () => {
    stopped = true;
    worker?.terminate();
    if (timer) clearInterval(timer);
  };
}

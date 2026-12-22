/** Reloj de `every` (ticker.ts): recibe el intervalo en ms y avisa en cada vuelta. */
let timer: ReturnType<typeof setInterval> | undefined;

self.onmessage = ({ data }: MessageEvent<number>) => {
  clearInterval(timer);
  timer = setInterval(() => self.postMessage(0), data);
};

export {};

import { loadSfx } from '../shared/avatar/sfx';

/**
 * Aviso sonoro corto de que la app empezó a escuchar (se oyó la frase de activación).
 * Dos tonos ascendentes de ~0,25 s; si el audio no está disponible no hace nada.
 */
export function playChime(): void {
  const prefs = loadSfx();
  if (!prefs.on || prefs.volume <= 0) return;
  try {
    const context = new AudioContext();
    const now = context.currentTime;
    [660, 990].forEach((hz, i) => {
      const osc = context.createOscillator();
      const gain = context.createGain();
      osc.type = 'sine';
      osc.frequency.value = hz;
      const start = now + i * 0.11;
      gain.gain.setValueAtTime(0.0001, start);
      gain.gain.exponentialRampToValueAtTime(Math.max(0.0002, 0.18 * prefs.volume * 2), start + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.16);
      osc.connect(gain).connect(context.destination);
      osc.start(start);
      osc.stop(start + 0.18);
    });
    setTimeout(() => void context.close(), 600);
  } catch {
    /* sin audio: el aviso visual alcanza */
  }
}

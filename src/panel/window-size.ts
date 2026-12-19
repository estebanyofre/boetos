import { getCurrentWindow, LogicalSize } from '@tauri-apps/api/window';

/** Borde o esquina desde donde se redimensiona (los nombres que entiende Tauri). */
export type ResizeDirection = 'East' | 'North' | 'NorthEast' | 'NorthWest' | 'South' | 'SouthEast' | 'SouthWest' | 'West';

const KEY = 'boetos.panel-size';
const MIN = { width: 428, height: 448 };
const MAX = { width: 3000, height: 2000 };

/** Tamaños predefinidos del panel, en píxeles lógicos (incluyen el margen transparente de 14 px por lado). */
export const sizePresets = {
  compact: { width: 640, height: 560 },
  normal: { width: 848, height: 698 },
  large: { width: 1120, height: 860 },
} as const;
export type SizePreset = keyof typeof sizePresets;

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, Math.round(value)));

/**
 * Cambia el tamaño de la ventana del panel (px lógicos) y lo recuerda.
 * Se ajusta a los límites de la ventana; falla si el host rechaza el cambio.
 */
export async function setPanelSize(width: number, height: number) {
  const size = { width: clamp(width, MIN.width, MAX.width), height: clamp(height, MIN.height, MAX.height) };
  await getCurrentWindow().setSize(new LogicalSize(size.width, size.height));
  save(size);
}

function save(size: { width: number; height: number }) {
  try { localStorage.setItem(KEY, JSON.stringify(size)); } catch { /* sin almacenamiento: no se recuerda */ }
}

/** Reaplica el tamaño que la persona había dejado. Sin tamaño guardado no hace nada. */
export async function restorePanelSize() {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? 'null') as { width: number; height: number } | null;
    if (stored && Number.isFinite(stored.width) && Number.isFinite(stored.height)) await setPanelSize(stored.width, stored.height);
  } catch { /* tamaño guardado ilegible o ventana no disponible */ }
}

/** Guarda el tamaño cada vez que la persona lo cambia arrastrando un borde. Devuelve cómo dejar de seguirlo. */
export function watchPanelSize() {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const onResize = () => {
    clearTimeout(timer);
    timer = setTimeout(() => save({ width: window.innerWidth, height: window.innerHeight }), 400);
  };
  window.addEventListener('resize', onResize);
  return () => { clearTimeout(timer); window.removeEventListener('resize', onResize); };
}

/** Empieza a redimensionar desde un borde o esquina; el sistema sigue el arrastre. */
export function startResize(direction: ResizeDirection) {
  void getCurrentWindow().startResizeDragging(direction).catch(() => {});
}

// Diagramas Mermaid como imagen. La librería es pesada y se carga solo al aparecer el primero.
import type { ThemePaletteView } from './ipc.generated';

/** Mermaid es un singleton con estado global: los dibujos van de a uno. */
let queue: Promise<unknown> = Promise.resolve();
let serial = 0;
const cache = new Map<string, string>();
const CACHE_LIMIT = 50;

/**
 * Dibuja `code` (sintaxis Mermaid) con los colores de `palette` y devuelve un data URL SVG
 * para usar en un `<img>`: así el diagrama no puede ejecutar scripts ni pedir recursos.
 * Rechaza si la sintaxis es inválida o la librería no carga.
 */
export function renderDiagram(code: string, palette: ThemePaletteView): Promise<string> {
  const key = `${JSON.stringify(palette)}\n${code}`;
  const cached = cache.get(key);
  if (cached) return Promise.resolve(cached);
  const result = queue.then(async () => {
    const { default: mermaid } = await import('mermaid');
    const raised = palette.raised ?? palette.surface;
    mermaid.initialize({
      startOnLoad: false,
      // Lo que escribe un modelo no es de fiar: sin enlaces ni imágenes http(s).
      securityLevel: 'stricter',
      suppressErrorRendering: true,
      fontFamily: 'system-ui, sans-serif',
      theme: 'base',
      themeVariables: {
        darkMode: true,
        background: palette.surface,
        primaryColor: raised,
        primaryTextColor: palette.ink,
        primaryBorderColor: palette.accent,
        secondaryColor: palette.surface,
        tertiaryColor: palette.base,
        lineColor: palette.muted,
        textColor: palette.ink,
      },
    });
    const id = `mermaid-${++serial}`;
    try {
      const { svg } = await mermaid.render(id, code);
      const url = toDataUrl(svg);
      if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value!);
      cache.set(key, url);
      return url;
    } finally {
      // Si el dibujo falla, mermaid puede dejar su nodo temporal en el documento.
      document.getElementById(`d${id}`)?.remove();
    }
  });
  queue = result.catch(() => {});
  return result;
}

/** SVG como XML válido y con tamaño propio (mermaid lo entrega al 100 % del contenedor). */
function toDataUrl(markup: string): string {
  const svg = new DOMParser().parseFromString(markup, 'text/html').querySelector('svg');
  if (!svg) throw new Error('mermaid: sin SVG');
  const [, , width, height] = (svg.getAttribute('viewBox') ?? '').split(/[\s,]+/).map(Number);
  if (width > 0 && height > 0) {
    svg.setAttribute('width', String(Math.ceil(width)));
    svg.setAttribute('height', String(Math.ceil(height)));
    svg.style.removeProperty('max-width');
  }
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(svg))}`;
}

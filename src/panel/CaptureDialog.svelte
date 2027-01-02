<script lang="ts">
  import { t } from '../shared/i18n.svelte';
  import { crop, type Area } from './screen-capture';

  /** Muestra la captura, deja recortarla y entrega exactamente lo que se va a adjuntar. */
  let { url, onattach, onclose }: {
    url: string;
    onattach: (image: Blob) => void;
    onclose: () => void;
  } = $props();

  let start = $state<{ x: number; y: number }>();
  let area = $state<Area>();

  function point(event: PointerEvent) {
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const within = (value: number) => Math.min(1, Math.max(0, value));
    return { x: within((event.clientX - box.left) / box.width), y: within((event.clientY - box.top) / box.height) };
  }

  function down(event: PointerEvent) {
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    start = point(event);
    area = undefined;
  }

  function move(event: PointerEvent) {
    if (!start) return;
    const end = point(event);
    area = { x: Math.min(start.x, end.x), y: Math.min(start.y, end.y), width: Math.abs(end.x - start.x), height: Math.abs(end.y - start.y) };
  }

  function up() {
    start = undefined;
    // Un clic sin arrastrar quita el recorte.
    if (area && (area.width < 0.02 || area.height < 0.02)) area = undefined;
  }

  async function attach() {
    onattach(await crop(url, area));
    onclose();
  }

  const percent = (value: number) => `${value * 100}%`;
</script>

<svelte:window onkeydown={(event) => { if (event.key === 'Escape') { event.stopPropagation(); onclose(); } }} />

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-label={t('capture.title')} data-testid="panel:capture">
    <p class="help">{t('capture.help')}</p>
    <div class="shot" onpointerdown={down} onpointermove={move} onpointerup={up} role="presentation" data-testid="panel:capture-shot">
      <img src={url} alt={t('capture.title')} draggable="false" />
      {#if area}
        <span class="area" data-testid="panel:capture-area" style:left={percent(area.x)} style:top={percent(area.y)}
          style:width={percent(area.width)} style:height={percent(area.height)}></span>
      {/if}
    </div>
    <div class="actions">
      <button type="button" onclick={onclose}>{t('files.cancel')}</button>
      <!-- svelte-ignore a11y_autofocus -->
      <button type="button" autofocus onclick={attach} data-testid="panel:capture-attach">{t(area ? 'capture.attachArea' : 'capture.attach')}</button>
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; z-index: 30; display: grid; place-items: center; padding: 16px; background: rgba(0, 0, 0, .6); }
  .dialog { max-width: 100%; max-height: 100%; overflow: auto; padding: 12px; color: var(--ink); background: var(--raised); border: 1px solid var(--line); border-radius: 12px; }
  .help { margin: 0 0 8px; font-size: .82rem; color: var(--muted); }
  .shot { position: relative; display: inline-block; max-width: 100%; cursor: crosshair; touch-action: none; user-select: none; }
  img { display: block; max-width: 100%; max-height: 60vh; }
  .area { position: absolute; border: 2px solid var(--aqua); box-shadow: 0 0 0 9999px rgba(0, 0, 0, .45); pointer-events: none; }
  .shot { overflow: hidden; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 8px; }
  button { padding: 4px 12px; color: var(--ink); background: var(--field); border: 1px solid var(--line); border-radius: 8px; }
</style>

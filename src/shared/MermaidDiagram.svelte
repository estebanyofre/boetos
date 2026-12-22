<script lang="ts">
  import { t } from './i18n.svelte';
  import { renderDiagram } from './mermaid';
  import { active } from './theme/theme.svelte';

  /** Un bloque `mermaid` ya cerrado: diagrama, o su código si se pide o no se puede dibujar. */
  let { code }: { code: string } = $props();

  let url = $state('');
  let failed = $state(false);
  let showCode = $state(false);

  $effect(() => {
    let stale = false;
    failed = false;
    renderDiagram(code, active.theme.palette).then(
      (next) => { if (!stale) url = next; },
      (error) => {
        if (stale) return;
        url = '';
        failed = true;
        console.warn('mermaid: no se pudo dibujar', error instanceof Error ? error.name : typeof error);
      },
    );
    return () => { stale = true; };
  });
</script>

<div class="diagram" data-testid="diagram">
  {#if failed}
    <p class="notice" role="status">{t('diagram.invalid')}</p>
  {:else if url}
    <button type="button" class="toggle" aria-pressed={showCode} onclick={() => showCode = !showCode}>
      {showCode ? t('diagram.showDiagram') : t('diagram.showCode')}
    </button>
  {/if}
  {#if url && !showCode}
    <div class="canvas"><img src={url} alt={t('diagram.alt')} /></div>
  {:else}
    <pre><code>{code}</code></pre>
  {/if}
</div>

<style>
  .diagram { min-width: 0; }
  .canvas { max-height: 60vh; overflow: auto; }
  img { display: block; max-width: none; }
  .toggle { margin-bottom: 4px; padding: 2px 8px; font-size: .75rem; color: var(--muted); background: transparent; border: 1px solid var(--line); border-radius: 999px; cursor: pointer; }
  .toggle:hover { color: var(--ink); background: var(--hover); }
  .notice { margin: 0 0 4px; font-size: .78rem; color: var(--muted); }
  pre { margin: 0; }
</style>

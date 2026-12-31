<script lang="ts">
  import { onDestroy, tick } from 'svelte';
  import Icon from './Icon.svelte';
  import { t } from './i18n.svelte';

  let { label, text }: { label: string; text: () => string } = $props();
  let feedback = $state<'ok' | 'failed'>();
  let timer: ReturnType<typeof setTimeout>;
  let request = 0;
  onDestroy(() => { request++; clearTimeout(timer); });

  /** Alternativa para WebViews que sirven el panel con un protocolo sin Async Clipboard. */
  function copyFromSelection(value: string): boolean {
    const focused = document.activeElement;
    const field = document.createElement('textarea');
    field.value = value;
    field.readOnly = true;
    field.style.cssText = 'position:fixed;inset-block-start:0;opacity:0';
    document.body.append(field);
    try {
      field.select();
      return document.execCommand('copy');
    } finally {
      field.remove();
      if (focused instanceof HTMLElement) focused.focus({ preventScroll: true });
    }
  }

  /** Copia el texto fuente en respuesta al clic o a la activación por teclado. */
  async function copy() {
    const current = ++request;
    clearTimeout(timer);
    feedback = undefined;
    let outcome: 'ok' | 'failed' = 'ok';
    try {
      const value = text();
      if (navigator.clipboard) await navigator.clipboard.writeText(value);
      else if (!copyFromSelection(value)) outcome = 'failed';
    } catch {
      outcome = 'failed';
    }
    await tick();
    if (current !== request) return;
    feedback = outcome;
    timer = setTimeout(() => { feedback = undefined; }, 2000);
  }
</script>

<span class="copy">
  <button type="button" aria-label={label} title={label} onclick={copy}>
    <Icon name={feedback === 'ok' ? 'check' : 'copy'} size={14} />
  </button>
  <span role="status">{feedback === 'ok' ? t('copy.done') : feedback === 'failed' ? t('copy.failed') : ''}</span>
</span>

<style>
  .copy { display: inline-flex; align-items: center; gap: 4px; font-size: .78rem; color: var(--muted); }
  button {
    display: inline-grid; place-items: center; min-inline-size: 26px; min-block-size: 26px;
    color: var(--ink); background: var(--base); border: 1px solid var(--outline); border-radius: 6px;
    cursor: pointer;
  }
  button:hover, button:focus-visible { color: var(--aqua); }
</style>

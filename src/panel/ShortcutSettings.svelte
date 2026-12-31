<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { ShortcutAction, ShortcutView } from '../shared/ipc.generated';
  import {
    acceleratorFrom, captureShortcut, loadShortcuts, setShortcut, shortcutLabel, shortcuts,
  } from './shortcuts.svelte';

  /** Acción cuyo botón está esperando la combinación nueva. */
  let capturing = $state<ShortcutAction>();
  let failure = $state<{ action?: ShortcutAction; code: string }>();
  let busy = $state(false);

  onMount(() => {
    loadShortcuts().catch((code) => { failure = { code: String(code) }; });
  });
  onDestroy(() => stop());

  /** Deja de capturar sin cambiar nada y devuelve los atajos al sistema. */
  function stop() {
    if (!capturing) return;
    capturing = undefined;
    void captureShortcut(false).catch(() => {});
  }

  async function start(action: ShortcutAction) {
    if (busy) return;
    failure = undefined;
    capturing = action;
    try {
      await captureShortcut(true);
    } catch (code) {
      capturing = undefined;
      failure = { action, code: String(code) };
    }
  }

  /** Guarda el cambio; si el host lo rechaza, sigue el anterior y se explica por qué. */
  async function change(action: ShortcutAction, accelerator?: string) {
    busy = true;
    failure = undefined;
    try {
      await setShortcut(action, accelerator);
    } catch (code) {
      failure = { action, code: String(code) };
      // La captura soltó los atajos; si el pedido no llegó a retomarlos, se hace acá.
      void captureShortcut(false).catch(() => {});
    }
    busy = false;
  }

  /** Escape cancela y Tab sigue su camino; cualquier otra combinación se toma como atajo. */
  function capture(event: KeyboardEvent, action: ShortcutAction) {
    if (capturing !== action) return;
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey;
    if (event.key === 'Tab' && plain) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape' && plain && !event.shiftKey) {
      stop();
      return;
    }
    const accelerator = acceleratorFrom(event);
    if (!accelerator || event.repeat) return;
    capturing = undefined;
    void change(action, accelerator);
  }

  const name = (item: ShortcutView) => t(`shortcut.${item.action}`);
</script>

<h3>{t('shortcut.title')}</h3>
<p class="help" id="shortcut-help">{t('shortcut.help')}</p>
<ul>
  {#each shortcuts.items as item (item.action)}
    <li data-testid={`shortcut-${item.action}`}>
      <span class="name">{name(item)}</span>
      <button type="button" class="secondary keys" aria-describedby="shortcut-help"
        aria-label={capturing === item.action
          ? t('shortcut.waiting', { name: name(item) })
          : t('shortcut.change', { name: name(item), keys: shortcutLabel(item.accelerator) })}
        disabled={item.source === 'env' || busy}
        onclick={() => start(item.action)} onkeydown={(event) => capture(event, item.action)}
        onblur={() => { if (capturing === item.action) stop(); }}>
        {capturing === item.action ? t('shortcut.press') : shortcutLabel(item.accelerator)}
      </button>
      <button type="button" class="secondary" disabled={item.source === 'env' || busy || !item.accelerator}
        aria-label={t('shortcut.clearOne', { name: name(item) })} onclick={() => change(item.action, '')}>
        {t('shortcut.clear')}
      </button>
      <button type="button" class="secondary" disabled={item.source !== 'custom' || busy}
        aria-label={t('shortcut.resetOne', { name: name(item) })} onclick={() => change(item.action)}>
        {t('shortcut.reset')}
      </button>
      {#if item.source === 'env'}<p class="help note">{t('shortcut.env')}</p>{/if}
      {#if item.accelerator && !item.registered}
        <p class="note" role="alert" data-testid={`shortcut-unregistered-${item.action}`}>{t('shortcut.unregistered')}</p>
      {/if}
      {#if failure?.action === item.action}
        <p class="note" role="alert" data-testid="shortcut-error">
          {lookup(`shortcut.error.${failure?.code}`, undefined, t('error.unknown'))}
        </p>
      {/if}
    </li>
  {/each}
</ul>
{#if failure && !failure.action}<p role="alert">{t('error.unknown')}</p>{/if}

<style>
  h3 { margin: 18px 0 0; font-size: .95rem; }
  .help { margin: 4px 0 0; color: var(--muted); font-size: .8rem; }
  ul { list-style: none; margin: 8px 0 0; padding: 0; display: grid; gap: 8px; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .name { flex: 1 1 140px; font-size: .86rem; }
  .keys { min-inline-size: 190px; }
  .note { flex-basis: 100%; margin: 0; font-size: .8rem; }
</style>

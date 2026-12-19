<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { lookup, t } from '../shared/i18n.svelte';

  let enabled = $state(false);
  let ready = $state(false);
  let busy = $state(false);
  let error = $state<string>();

  onMount(() => {
    invoke<boolean>('get_autostart')
      .then((value) => { enabled = value; })
      .catch((code) => { error = String(code); })
      .finally(() => { ready = true; });
  });

  /** Aplica el cambio y muestra el estado real que informa el sistema, no el pedido. */
  async function toggle(want: boolean) {
    busy = true;
    error = undefined;
    try {
      enabled = await invoke<boolean>('set_autostart', { enabled: want });
    } catch (code) {
      error = String(code);
      enabled = await invoke<boolean>('get_autostart').catch(() => !want);
    }
    busy = false;
  }
</script>

<section class="system" aria-label={t('tab.system')}>
  <label class="check-label" for="autostart">
    <input id="autostart" type="checkbox" data-testid="autostart" checked={enabled}
      disabled={!ready || busy} onchange={(event) => toggle(event.currentTarget.checked)} />
    {t('system.autostart')}
  </label>
  <p class="help">{t('system.autostartHelp')}</p>
  {#if error}<p role="alert" data-testid="autostart-error">{lookup(`system.${error}`, {}, t('profiles.error'))}</p>{/if}
</section>

<style>
  .system { display: grid; gap: 2px; max-width: 640px; }
  .help { margin: 4px 0 0; color: var(--muted); font-size: .8rem; }
</style>

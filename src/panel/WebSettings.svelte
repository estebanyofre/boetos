<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';

  const key = 'web.search_url';
  let active = $state('');
  let draft = $state('');
  let ready = $state(false);
  let saving = $state(false);
  let invalid = $state(false);
  let status = $state<'' | 'web.load_error' | 'web.save_error' | 'web.storage_error' | 'settings.saved'>('');

  onMount(async () => {
    try {
      const stored = await invoke<Record<string, unknown>>('ui_settings_get');
      const value = stored[key];
      active = draft = typeof value === 'string' ? value : '';
      ready = true;
    } catch {
      status = 'web.load_error';
    }
  });

  /** Aplica la dirección escrita o apaga el servicio si `address` está vacío.
   *  Muestra el valor confirmado por el host o avisa si se rechazó el cambio. */
  async function save(address: string) {
    if (saving) return;
    saving = true;
    invalid = false;
    status = '';
    try {
      const stored = await invoke<Record<string, unknown>>('ui_settings_set', { patch: { [key]: address } });
      if (typeof stored[key] !== 'string') throw new Error('storage');
      active = draft = stored[key];
      status = 'settings.saved';
    } catch (error) {
      invalid = error === 'invalid';
      status = invalid ? 'web.save_error' : 'web.storage_error';
    } finally {
      saving = false;
    }
  }
</script>

<p id="web-service-help">{t('web.help')}</p>
{#if ready}
  <p class="current" data-testid="web-service-current">
    {active ? t('web.active', { address: active }) : t('web.off')}
  </p>
  <form onsubmit={(event) => { event.preventDefault(); void save(draft.trim()); }}>
    <label for="web-address">{t('web.address')}</label>
    <input id="web-address" name="address" type="url" required maxlength="2048"
      bind:value={draft} autocapitalize="none" autocorrect="off" spellcheck="false"
      aria-describedby="web-service-help web-service-status" aria-invalid={invalid || undefined}
      oninput={() => { invalid = false; status = ''; }} />
    <div class="actions">
      <button class="reply-version" type="submit" disabled={saving}>{t('web.save')}</button>
      {#if active}
        <button class="reply-version" type="button" disabled={saving} onclick={() => void save('')}>{t('web.disable')}</button>
      {/if}
    </div>
  </form>
{/if}
<p id="web-service-status" role="status">{status ? t(status) : ''}</p>

<style>
  p { margin: 0; }
  form { display: grid; gap: .5rem; max-inline-size: 36rem; }
  input { min-inline-size: 0; padding: .5rem; border: 1px solid var(--line); border-radius: .4rem; background: var(--base); color: inherit; font: inherit; }
  .actions { display: flex; flex-wrap: wrap; gap: .5rem; }
  button { min-block-size: 1.5rem; }
  .current { overflow-wrap: anywhere; }
</style>

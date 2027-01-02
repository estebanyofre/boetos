<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';
  import type { BrowserAction, BrowserView } from '../shared/ipc.generated';

  /** Navegador controlado y sitios con clave guardada (la clave no se puede volver a ver). */
  let view = $state<BrowserView>();
  let failed = $state(false);

  async function run(request: BrowserAction) {
    failed = false;
    try {
      view = await invoke<BrowserView>('browser_manage', { request });
    } catch {
      failed = true;
    }
  }

  onMount(() => run({ action: 'get' }));
</script>

{#if view?.supported}
  <section aria-labelledby="browser-settings">
    <h3 id="browser-settings">{t('browser.title')}</h3>
    <p>{t('browser.help')}</p>
    <label>
      <input type="checkbox" data-testid="browser-enabled" checked={view.enabled}
        onchange={(event) => run({ action: 'set_enabled', enabled: event.currentTarget.checked })} />
      {t('browser.enable')}
    </label>
    {#if view.enabled}
      <button type="button" onclick={() => run({ action: 'show' })}>{t('browser.show')}</button>
    {/if}
    {#if view.logins.length}
      <ul>
        {#each view.logins as login (login.origin)}
          <li data-testid="browser-login">
            {login.origin} · {login.user}
            <button type="button" onclick={() => run({ action: 'forget', origin: login.origin })}>{t('browser.forget')}</button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if failed}<p role="alert">{t('browser.failed')}</p>{/if}
  </section>
{/if}

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, p { margin: 0; }
  ul { margin: 0; padding-inline-start: 1.1rem; overflow-wrap: anywhere; }
</style>

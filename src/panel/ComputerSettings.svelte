<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { locale, t } from '../shared/i18n.svelte';
  import type { ComputerView } from '../shared/ipc.generated';

  /** Usar la PC: encendido, programas autorizados y lo que se hizo. */
  let view = $state<ComputerView>();
  let chosen = $state('');
  let failed = $state(false);

  async function load() {
    try {
      view = await invoke<ComputerView>('computer_get');
    } catch {
      /* sin anfitrión no hay nada que cambiar */
    }
  }

  onMount(load);

  async function save(enabled: boolean, programs: string[]) {
    failed = false;
    try {
      view = await invoke<ComputerView>('computer_set', { enabled, programs });
      chosen = '';
    } catch {
      failed = true;
      await load();
    }
  }
</script>

{#if view?.supported}
  <section aria-labelledby="computer-settings">
    <h3 id="computer-settings">{t('computer.title')}</h3>
    <p>{t('computer.help')}</p>
    <label>
      <input type="checkbox" data-testid="computer-enabled" checked={view.enabled}
        onchange={(event) => view && void save(event.currentTarget.checked, view.programs)} />
      {t('computer.enable')}
    </label>
    <ul>
      {#each view.programs as program (program)}
        <li>{program}
          <button type="button" aria-label={t('computer.remove', { name: program })}
            onclick={() => view && void save(view.enabled, view.programs.filter((item) => item !== program))}>×</button></li>
      {/each}
    </ul>
    <label>{t('computer.add')}
      <select data-testid="computer-add" bind:value={chosen} onfocus={load}>
        <option value=""></option>
        {#each view.open.filter((item) => !view?.programs.includes(item.program)) as item (item.program)}
          <option value={item.program}>{item.program} - {item.title}</option>
        {/each}
      </select>
      <button type="button" disabled={!chosen} onclick={() => view && void save(view.enabled, [...view.programs, chosen])}>{t('computer.allow')}</button>
    </label>
    {#if failed}<p role="alert">{t('computer.failed')}</p>{/if}
    <details ontoggle={(event) => { if (event.currentTarget.open) void load(); }}>
      <summary>{t('computer.log')}</summary>
      <ul class="log" data-testid="computer-log">
        {#each view.log as entry, index (index)}
          <li><span>{new Date(entry.at * 1000).toLocaleString(locale.lang)}</span> <strong>{entry.program}</strong> {entry.what} - {entry.result}</li>
        {:else}
          <li>{t('computer.empty')}</li>
        {/each}
      </ul>
    </details>
  </section>
{/if}

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, p { margin: 0; }
  ul { margin: 0; padding-inline-start: 1.25rem; overflow-wrap: anywhere; }
  .log { max-height: 14rem; overflow: auto; font-size: .82rem; }
</style>

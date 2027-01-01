<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';
  import type { BriefingView } from '../shared/ipc.generated';

  /** Ajustes del resumen de la mañana y las preferencias que dejaron las reacciones. */
  const sources = ['reminders', 'chats', 'projects', 'automations'] as const;
  let view = $state<BriefingView | null>(null);
  let busy = $state(false);
  let error = $state('');

  async function send(request: Record<string, unknown>) {
    busy = true;
    error = '';
    try {
      view = await invoke<BriefingView>('briefing', { request });
    } catch (failure) {
      error = t(failure === 'invalid_input' ? 'briefing.invalid' : 'briefing.failed');
    } finally {
      busy = false;
    }
  }

  onMount(() => void send({ op: 'get' }));
  const save = () => view && send({ op: 'save', settings: view.settings });
</script>

{#if view}
  <section aria-labelledby="briefing-settings" data-testid="briefing-settings">
    <h3 id="briefing-settings">{t('briefing.title')}</h3>
    <p>{t('briefing.help')}</p>
    <label><input type="checkbox" bind:checked={view.settings.enabled} onchange={save} />{t('briefing.enable')}</label>
    <label>{t('briefing.time')}<input type="time" bind:value={view.settings.time} onchange={save} /></label>
    <fieldset>
      <legend>{t('briefing.days')}</legend>
      {#each view.settings.days as _, index (index)}
        <label><input type="checkbox" bind:checked={view.settings.days[index]} onchange={save} />{t(`cron.day.${(['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'] as const)[index]}`)}</label>
      {/each}
    </fieldset>
    <fieldset>
      <legend>{t('briefing.sources')}</legend>
      {#each sources as source (source)}
        <label><input type="checkbox" bind:checked={view.settings[source]} onchange={save} />{t(`briefing.source.${source}`)}</label>
      {/each}
    </fieldset>
    <label>{t('briefing.cap')}<input type="number" min="2000" max="200000" step="1000" bind:value={view.settings.max_tokens} onchange={save} /></label>
    <p>{t('briefing.used')}: {view.tokens}</p>
    <button type="button" disabled={busy} onclick={() => send({ op: 'run' })}>{t('briefing.now')}</button>
    {#if view.preferences.length}
      <h4>{t('briefing.preferences')}</h4>
      <ul data-testid="briefing-preferences">
        {#each view.preferences as preference (preference.topic)}
          <li>
            {t(preference.liked ? 'briefing.useful' : 'briefing.useless')}: {preference.topic}
            <button type="button" class="secondary" onclick={() => send({ op: 'forget', topic: preference.topic })}>{t('briefing.forget')}</button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </section>
{/if}

<style>
  section, fieldset { display: flex; flex-direction: column; gap: .4rem; }
  fieldset { flex-flow: row wrap; }
</style>

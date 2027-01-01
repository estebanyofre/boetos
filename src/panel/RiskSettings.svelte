<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { locale, t } from '../shared/i18n.svelte';

  /** Ajustes del revisor de riesgos del nivel Automático y lo que revisó. */
  type Review = { at: number; action: string; braked: boolean; reason: string | null };
  const key = 'risk.model_review';
  let model = $state(true);
  let reviews = $state<Review[]>([]);
  let ready = $state(false);

  onMount(async () => {
    try {
      const settings = await invoke<Record<string, unknown>>('ui_settings_get');
      model = settings[key] !== false;
      ready = true;
    } catch { /* sin anfitrión no hay nada que cambiar */ }
  });

  async function change(input: HTMLInputElement) {
    const checked = input.checked;
    input.checked = model;
    try {
      const settings = await invoke<Record<string, unknown>>('ui_settings_set', { patch: { [key]: checked } });
      model = settings[key] !== false;
    } catch { /* queda como estaba */ }
  }

  async function show(open: boolean) {
    if (open) reviews = await invoke<Review[]>('risk_reviews').catch(() => []);
  }
</script>

<section aria-labelledby="risk-settings">
  <h3 id="risk-settings">{t('risk.title')}</h3>
  <p>{t('risk.help')}</p>
  <label>
    <input type="checkbox" checked={model} disabled={!ready} onchange={(event) => void change(event.currentTarget)} />
    {t('risk.model')}
  </label>
  <details ontoggle={(event) => void show(event.currentTarget.open)}>
    <summary>{t('risk.log')}</summary>
    {#if reviews.length}
      <ul data-testid="risk-log">
        {#each reviews as review, index (index)}
          <li>
            <span>{new Date(review.at * 1000).toLocaleString(locale.lang)}</span>
            <strong>{t(review.braked ? 'risk.braked' : 'risk.allowed')}</strong>
            {review.action}{review.reason ? ` — ${review.reason}` : ''}
          </li>
        {/each}
      </ul>
    {:else}
      <p>{t('risk.empty')}</p>
    {/if}
  </details>
</section>

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, p { margin: 0; }
  ul { max-height: 14rem; margin: .25rem 0 0; padding-inline-start: 1.25rem; overflow: auto; overflow-wrap: anywhere; font-size: .82rem; }
</style>

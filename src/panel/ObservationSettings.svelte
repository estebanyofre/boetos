<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { locale, t } from '../shared/i18n.svelte';
  import type { ObserveProposalView, ObserveView } from '../shared/ipc.generated';

  /** Descubrir qué automatizar: encendido, exclusiones, lo anotado y las propuestas. */
  let view = $state<ObserveView>();
  let failed = $state(false);
  let excluded = $state('');

  const when = (seconds: number) => new Date(seconds * 1000).toLocaleString(locale.lang);

  async function apply(request: () => Promise<ObserveView>) {
    failed = false;
    try {
      view = await request();
      excluded = view.excluded.join(', ');
    } catch {
      failed = true;
    }
  }

  const load = () => apply(() => invoke<ObserveView>('observe_get'));
  const dismiss = (key: string) => apply(() => invoke<ObserveView>('observe_dismiss', { key }));
  const clear = () => apply(() => invoke<ObserveView>('observe_clear'));

  onMount(load);

  function save(change: Partial<Pick<ObserveView, 'enabled' | 'paused' | 'screen_text'>>) {
    if (!view) return;
    const { enabled, paused, screen_text } = { ...view, ...change };
    const names = excluded.split(',').map((name) => name.trim()).filter(Boolean);
    void apply(() => invoke<ObserveView>('observe_set', { enabled, paused, screenText: screen_text, excluded: names }));
  }

  /** El texto que se mandaría: queda en el campo del chat para leerlo, cambiarlo o no enviarlo. */
  function compose(proposal: ObserveProposalView) {
    const text = t(proposal.kind === 'request' ? 'observe.askRequest' : 'observe.askSequence', {
      times: proposal.times, steps: proposal.steps.join(' → '),
    });
    window.dispatchEvent(new CustomEvent('boetos:compose', { detail: text }));
  }
</script>

{#if view?.supported}
  <section aria-labelledby="observe-settings">
    <h3 id="observe-settings">{t('observe.title')}</h3>
    <p>{t('observe.help')}</p>
    <label>
      <input type="checkbox" data-testid="observe-enabled" checked={view.enabled}
        onchange={(event) => save({ enabled: event.currentTarget.checked, paused: false })} />
      {t('observe.enable')}
    </label>
    {#if view.enabled}
      <label>
        <input type="checkbox" checked={view.paused} onchange={(event) => save({ paused: event.currentTarget.checked })} />
        {t('observe.pause')}
      </label>
      <label>
        <input type="checkbox" data-testid="observe-text" checked={view.screen_text}
          onchange={(event) => save({ screen_text: event.currentTarget.checked })} />
        {t('observe.screenText')}
      </label>
      <label class="field">{t('observe.excluded')}
        <input data-testid="observe-excluded" bind:value={excluded} onchange={() => save({})} autocomplete="off" spellcheck="false" />
      </label>
      <h4>{t('observe.proposals')}</h4>
      {#each view.proposals as proposal (proposal.key)}
        <article data-testid="observe-proposal">
          <strong>{t(proposal.kind === 'request' ? 'observe.request' : 'observe.sequence', { times: proposal.times })}</strong>
          <p>{proposal.steps.join(' → ')}</p>
          <small>{proposal.when.map(when).join(' · ')}</small>
          <div class="actions">
            <button type="button" onclick={() => compose(proposal)}>{t('observe.accept')}</button>
            <button type="button" onclick={() => dismiss(proposal.key)}>{t('observe.dismiss')}</button>
          </div>
        </article>
      {:else}
        <p>{t('observe.none')}</p>
      {/each}
      <details ontoggle={(event) => { if (event.currentTarget.open) void load(); }}>
        <summary>{t('observe.recorded', { total: view.total })}</summary>
        <ul data-testid="observe-log">
          {#each view.recorded as entry, index (index)}
            <li><span>{when(entry.at)}</span> <strong>{entry.program}</strong> {entry.title}{entry.text ? ` - ${entry.text}` : ''}</li>
          {/each}
        </ul>
      </details>
    {/if}
    <button type="button" data-testid="observe-clear" onclick={clear}>{t('observe.clear')}</button>
    {#if failed}<p role="alert">{t('computer.failed')}</p>{/if}
  </section>
{/if}

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, h4, p { margin: 0; }
  article { display: grid; gap: .25rem; width: 100%; padding: .5rem; border: 1px solid var(--line); border-radius: .5rem; overflow-wrap: anywhere; }
  .actions { display: flex; gap: .5rem; flex-wrap: wrap; }
  .field { display: grid; gap: .25rem; width: 100%; }
  .field input { padding: .4rem; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: .4rem; }
  ul { max-height: 14rem; overflow: auto; margin: 0; padding-inline-start: 1.25rem; font-size: .82rem; overflow-wrap: anywhere; }
</style>

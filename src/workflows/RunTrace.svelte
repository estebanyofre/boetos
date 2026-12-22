<script lang="ts">
  import { locale, t, type MessageKey } from '../shared/i18n.svelte';
  import { countStates, lastSteps } from './graph';
  import { dateTime, durationText, preview } from './format';
  import HumanAnswer from './HumanAnswer.svelte';
  import { wf, pickRun, cancelRun, retryRun } from './store.svelte';

  /** Historial de ejecuciones y el detalle del paso elegido sobre el lienzo. */
  const steps = $derived(wf.runDetail?.steps ?? []);
  const counts = $derived(countStates(steps));
  const only = $derived(wf.selection.length === 1 ? wf.selection[0] : null);
  const chosen = $derived(only ? lastSteps(steps).get(only) : undefined);
  const attempts = $derived(only ? steps.filter((step) => step.node_id === only).length : 0);
</script>

<section class="wf-runs" aria-label={t('wf.runs')} data-testid="wf:runs">
  <h3>{t('wf.runs')}</h3>
  <ul>
    <li>
      <button class="wf-run" class:on={wf.runId === null} aria-pressed={wf.runId === null} onclick={() => void pickRun(null)}
        data-testid="wf:run:none">{t('wf.noTrace')}</button>
    </li>
    {#each wf.runs.slice(0, 30) as run (run.id)}
      <li>
        <button class="wf-run" class:on={wf.runId === run.id} aria-pressed={wf.runId === run.id}
          data-testid="wf:run:{run.id}" onclick={() => void pickRun(run.id)}>
          <span class="wf-chip" data-state={run.state}>{t(`wf.run.${run.state}` as MessageKey)}</span>
          {dateTime(run.started_at, locale.lang)}
          <small>{run.trigger_kind}{run.dry_run ? ` · ${t('wf.dry')}` : ''} · {durationText(run.duration_ms)}</small>
        </button>
      </li>
    {:else}
      <li class="muted">{t('wf.noRuns')}</li>
    {/each}
  </ul>
  {#if wf.runDetail}
    {@const run = wf.runDetail.run}
    <div class="wf-trace" data-testid="wf:trace">
      <p>
        <span class="wf-chip" data-state={run.state}>{t(`wf.run.${run.state}` as MessageKey)}</span>
        {durationText(run.duration_ms)} · {run.tokens} {t('wf.tokens')}
        {#if run.state === 'running' || run.state === 'queued' || run.state === 'waiting_for_human'}
          <button class="wf-btn" onclick={() => void cancelRun(run.id)}>{t('wf.cancel')}</button>
        {:else if run.state === 'failed' || run.state === 'interrupted' || run.state === 'cancelled'}
          <button class="wf-btn" disabled={wf.busy} data-testid="wf:retry" onclick={() => void retryRun(run)}>{t('wf.retryStep')}</button>
        {/if}
      </p>
      {#if run.error}<p class="wf-error" role="alert">{run.error}</p>{/if}
      <p class="muted">{Object.entries(counts).map(([state, n]) => `${n} ${t(`wf.step.${state}` as MessageKey)}`).join(' · ')}</p>
    </div>
    {#each steps.filter((step) => step.state === 'waiting') as step (`${step.run_id}/${step.path}`)}
      <HumanAnswer {step} />
    {/each}
    {#if chosen}
      <div class="wf-node-detail" data-testid="wf:node-detail">
        <h4>{chosen.node_id} <span class="wf-chip" data-state={chosen.state}>{t(`wf.step.${chosen.state}` as MessageKey)}</span></h4>
        <p class="muted">{t('wf.attempts')}: {attempts} · {durationText(chosen.duration_ms)} · {chosen.tokens} {t('wf.tokens')}</p>
        <h5>{t('wf.input')}</h5><pre>{preview(chosen.input)}</pre>
        <h5>{t('wf.output')}</h5><pre>{preview(chosen.output)}</pre>
        {#if chosen.error}<h5>{t('wf.error')}</h5><pre class="wf-error">{chosen.error}</pre>{/if}
        {#if chosen.note}<p class="muted">{chosen.note}</p>{/if}
      </div>
    {:else if only}
      <p class="muted">{t('wf.step.idle')}</p>
    {/if}
  {/if}
</section>

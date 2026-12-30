<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { locale, lookup, t } from '../shared/i18n.svelte';
  import type { HistoryCountView, LimitsView } from '../shared/ipc.generated';
  import { confirmAction } from './confirm.svelte';

  const MINUTES = [5, 15, 30, 60, 120, 240];
  const TOKENS = [100_000, 250_000, 500_000, 1_000_000, 2_000_000, 5_000_000];
  const DAYS = [7, 30, 90, 180, 365];

  let limits = $state<LimitsView>();
  let busy = $state(false);
  let error = $state('');
  let done = $state('');

  onMount(() => {
    invoke<LimitsView>('get_limits').then((view) => { limits = view; }, (code) => { error = String(code); });
  });

  /** Las opciones más el valor vigente, por si se guardó uno que no está en la lista. */
  const withCurrent = (options: number[], current: number | null | undefined) =>
    current && !options.includes(current) ? [...options, current].sort((a, b) => a - b) : options;

  /** Guarda un cambio; si el host lo rechaza, los selectores vuelven a lo vigente. */
  async function save(change: Partial<LimitsView>) {
    if (!limits) return false;
    busy = true;
    error = done = '';
    try {
      limits = await invoke<LimitsView>('set_limits', { limits: { ...limits, ...change } });
      return true;
    } catch (code) {
      error = String(code);
      return false;
    } finally {
      busy = false;
    }
  }

  /** Antes de conservar menos historial, muestra cuánto se borra y espera la confirmación. */
  async function retain(select: HTMLSelectElement) {
    const days = Number(select.value) || null;
    const before = limits?.keep_days ?? null;
    let accepted = true;
    if (days && (!before || days < before)) {
      busy = true;
      error = done = '';
      try {
        const count = await invoke<HistoryCountView>('preview_retention', { days });
        const total = count.tasks + count.runs + count.tool_calls + count.workflow_runs + count.reminders;
        accepted = await confirmAction(total
          ? t('limits.confirm', { days, runs: count.runs, tasks: count.tasks, workflows: count.workflow_runs, tools: count.tool_calls, reminders: count.reminders })
          : t('limits.confirmEmpty', { days }));
      } catch (code) {
        error = String(code);
        accepted = false;
      }
      busy = false;
    }
    if (accepted && await save({ keep_days: days })) {
      done = days ? t('limits.keepOn', { days }) : t('limits.keepAllOn');
    }
    // El valor elegido solo queda si se guardó.
    select.value = String(limits?.keep_days ?? 0);
  }

  async function choose(select: HTMLSelectElement, key: 'max_minutes' | 'max_tokens') {
    await save({ [key]: Number(select.value) });
    if (limits) select.value = String(limits[key]);
  }
</script>

<h3>{t('limits.title')}</h3>
<p class="help">{t('limits.help')}</p>
<div class="fields">
  <label>{t('limits.minutes')}
    <select data-testid="limit-minutes" disabled={!limits || busy} value={String(limits?.max_minutes ?? 30)}
      onchange={(event) => choose(event.currentTarget, 'max_minutes')}>
      {#each withCurrent(MINUTES, limits?.max_minutes) as value (value)}<option value={String(value)}>{t('limits.minutesValue', { value })}</option>{/each}
    </select>
  </label>
  <label>{t('limits.tokens')}
    <select data-testid="limit-tokens" disabled={!limits || busy} value={String(limits?.max_tokens ?? 1_000_000)}
      onchange={(event) => choose(event.currentTarget, 'max_tokens')}>
      {#each withCurrent(TOKENS, limits?.max_tokens) as value (value)}<option value={String(value)}>{t('limits.tokensValue', { value: value.toLocaleString(locale.lang) })}</option>{/each}
    </select>
  </label>
</div>
<h3>{t('limits.history')}</h3>
<div class="fields">
  <label>{t('limits.keep')}
    <select data-testid="limit-keep" aria-describedby="keep-help" disabled={!limits || busy} value={String(limits?.keep_days ?? 0)}
      onchange={(event) => retain(event.currentTarget)}>
      <option value="0">{t('limits.keepAll')}</option>
      {#each withCurrent(DAYS, limits?.keep_days) as value (value)}<option value={String(value)}>{t('limits.keepDays', { days: value })}</option>{/each}
    </select>
  </label>
</div>
<p class="help" id="keep-help">{t('limits.keepHelp')}</p>
<p class="help" role="status" data-testid="limits-done">{done}</p>
{#if error}<p role="alert" data-testid="limits-error">{lookup(`error.${error}`, {}, t('limits.error'))}</p>{/if}

<style>
  h3 { margin: 18px 0 0; font-size: .95rem; }
  .help { margin: 4px 0 0; color: var(--muted); font-size: .8rem; }
  .help:empty { display: none; }
  .fields { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 8px; }
  label { display: grid; gap: 4px; flex: 1 1 200px; max-width: 320px; font-size: .86rem; }
  select { padding: 8px; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
</style>

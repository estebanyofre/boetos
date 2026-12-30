<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import ScheduleMiss from '../shared/ScheduleMiss.svelte';
  import { locale, t, type MessageKey } from '../shared/i18n.svelte';
  import { wf } from './store.svelte';
  import { dateTime, triggerLine } from './format';

  /** Lista de workflows: nombre, estado, origen, último run y próxima ejecución. onpick abre uno (la app pide confirmar si hay cambios sin guardar). */
  let { onpick }: { onpick: (id: string) => void } = $props();
  const nextFire = (id: string) => {
    const times = wf.triggers.filter((item) => item.workflow_id === id && item.next_fire_at).map((item) => item.next_fire_at as number);
    return times.length ? Math.min(...times) : null;
  };

  /** Busca el último disparador omitido del workflow `id`, por hora prevista. */
  const lastMiss = (id: string) => wf.triggers
    .filter((item) => item.workflow_id === id && item.last_skip_at != null)
    .reduce<(typeof wf.triggers)[number] | undefined>((latest, item) =>
      (item.last_skip_at ?? 0) >= (latest?.last_skip_at ?? 0) ? item : latest, undefined);
</script>

<nav class="wf-list" aria-label={t('wf.list')} data-testid="wf:list">
  {#each wf.list as item (item.id)}
    {@const history = { last: wf.lastRun[item.id], missed: lastMiss(item.id) }}
    {@const next = nextFire(item.id)}
    <button class="wf-row" class:on={wf.stack[0] === item.id} aria-current={wf.stack[0] === item.id ? 'true' : undefined}
      data-testid="wf:row:{item.id}" onclick={() => onpick(item.id)}>
      <span class="top">
        <strong>{item.name}</strong>
        <span class="wf-chip" data-status={item.status}>{t(`wf.status.${item.status}` as MessageKey)}</span>
      </span>
      <small>{t(`wf.origin.${item.origin}` as MessageKey)} · v{item.current_version}</small>
      {#each wf.defTriggers[item.id] ?? [] as trigger, index (index)}
        <small class="muted">{triggerLine(trigger, locale.lang)}</small>
      {/each}
      <small>
        {#if history.last}
          <span class="wf-chip" data-state={history.last.state}>{t(`wf.run.${history.last.state}` as MessageKey)}</span>
          {dateTime(history.last.started_at, locale.lang)}
        {:else}{t('wf.never')}{/if}
      </small>
      {#if next}<small><Icon name="history" size={12} /> {t('wf.next')}: {dateTime(next, locale.lang)}</small>{/if}
      {#if history.missed?.last_skip_at != null}
        <ScheduleMiss at={history.missed.last_skip_at} reason={history.missed.last_skip_reason} trigger={history.missed.trigger_id} />
      {/if}
    </button>
  {:else}
    <p class="muted wf-empty" data-testid="wf:empty">{t('wf.empty')}</p>
  {/each}
</nav>

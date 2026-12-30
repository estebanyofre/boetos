<script lang="ts">
  import { locale, lookup, t } from './i18n.svelte';

  /** Última omisión: `at` es la hora prevista en segundos Unix; `reason` es el código del planificador. */
  let { at, reason, trigger }: { at: number; reason: string | null; trigger?: string } = $props();
  const date = $derived(new Date(at * 1000).toLocaleString(locale.lang, {
    dateStyle: 'short', timeStyle: 'short',
  }));
</script>

<small data-testid="schedule-miss">
  <span>
    {#if trigger}{trigger} · {/if}{t('schedule.missed', {
      at: date, reason: lookup(`schedule.reason.${reason}`, {}, t('schedule.reason.deadline')),
    })}
  </span>
</small>

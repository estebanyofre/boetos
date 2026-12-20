<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { CronPreview } from '../shared/ipc.generated';

  /**
   * Escritor de expresiones cron: se elige la frecuencia y la hora (o se escribe la expresión
   * a mano) y debajo se ve en qué momentos dispararía. Acepta 5 campos (`min hora día mes
   * díaSemana`) o 6 con los segundos primero (`seg min hora día mes díaSemana`), en hora local.
   *
   * `value` es la expresión resultante; `ok` indica que el host la validó y se acepta.
   */
  let { value = $bindable('0 9 * * *'), ok = $bindable(false) }: { value?: string; ok?: boolean } = $props();

  type Mode = 'minutes' | 'hourly' | 'daily' | 'weekdays' | 'weekly' | 'monthly' | 'custom';
  const modes: Mode[] = ['minutes', 'hourly', 'daily', 'weekdays', 'weekly', 'monthly', 'custom'];

  let mode = $state<Mode>('daily');
  let every = $state(15);
  let minute = $state(0);
  let time = $state('09:00');
  let weekday = $state(1);
  let monthDay = $state(1);
  let preview = $state<CronPreview>();

  const days = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'] as const;

  /** Arma la expresión a partir de los controles de la frecuencia elegida. */
  function build() {
    const [hh, mm] = time.split(':').map((part) => Number.parseInt(part, 10) || 0);
    switch (mode) {
      case 'minutes': value = `*/${Math.min(59, Math.max(1, Math.round(every)))} * * * *`; break;
      case 'hourly': value = `${Math.min(59, Math.max(0, Math.round(minute)))} * * * *`; break;
      case 'daily': value = `${mm} ${hh} * * *`; break;
      case 'weekdays': value = `${mm} ${hh} * * 1-5`; break;
      case 'weekly': value = `${mm} ${hh} * * ${weekday}`; break;
      case 'monthly': value = `${mm} ${hh} ${Math.min(31, Math.max(1, Math.round(monthDay)))} * *`; break;
      case 'custom': break;
    }
  }

  function pick(next: Mode) {
    mode = next;
    build();
  }

  /** Revisa la expresión en el host (sin guardar) cada vez que cambia. */
  $effect(() => {
    const expression = value;
    let stale = false;
    const timer = setTimeout(() => {
      invoke<CronPreview>('cron_preview', { expression })
        .then((result) => { if (!stale) { preview = result; ok = result.valid && !result.too_frequent; } })
        .catch(() => { if (!stale) { preview = undefined; ok = false; } });
    }, 200);
    return () => { stale = true; clearTimeout(timer); };
  });

  const format = (secs: number) => new Date(secs * 1000).toLocaleString(navigator.language, {
    weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', second: '2-digit',
  });
</script>

<fieldset class="cron" data-testid="cron-editor">
  <legend>{t('cron.legend')}</legend>
  <label>{t('cron.frequency')}
    <select value={mode} onchange={(event) => pick(event.currentTarget.value as Mode)} data-testid="cron-mode">
      {#each modes as item (item)}<option value={item}>{t(`cron.mode.${item}`)}</option>{/each}
    </select>
  </label>

  {#if mode === 'minutes'}
    <label>{t('cron.everyMinutes')}<input type="number" min="1" max="59" bind:value={every} oninput={build} data-testid="cron-every" /></label>
  {:else if mode === 'hourly'}
    <label>{t('cron.atMinute')}<input type="number" min="0" max="59" bind:value={minute} oninput={build} data-testid="cron-minute" /></label>
  {:else if mode !== 'custom'}
    {#if mode === 'weekly'}
      <label>{t('cron.weekday')}
        <select bind:value={weekday} onchange={build} data-testid="cron-weekday">
          {#each days as day, index (day)}<option value={index}>{t(`cron.day.${day}`)}</option>{/each}
        </select>
      </label>
    {/if}
    {#if mode === 'monthly'}
      <label>{t('cron.monthDay')}<input type="number" min="1" max="31" bind:value={monthDay} oninput={build} data-testid="cron-monthday" /></label>
    {/if}
    <label>{t('cron.time')}<input type="time" bind:value={time} oninput={build} data-testid="cron-time" /></label>
  {/if}

  <label>{t('cron.expression')}
    <input class="code" bind:value spellcheck="false" autocomplete="off" maxlength="120" data-testid="cron-expression"
      oninput={() => { mode = 'custom'; }} aria-describedby="cron-help" />
  </label>
  <p id="cron-help" class="hint">{t('cron.help')}</p>

  <div class="preview" role="status" data-testid="cron-preview">
    {#if !preview}
      <span class="hint">…</span>
    {:else if !preview.valid}
      <span class="bad" data-testid="cron-invalid">{t('cron.invalid')}</span>
    {:else if preview.too_frequent}
      <span class="bad" data-testid="cron-too-frequent">{t('cron.tooFrequent')}</span>
    {:else if preview.next.length}
      <span class="hint">{t('cron.next')}</span>
      <ul data-testid="cron-next">{#each preview.next as at (at)}<li>{format(at)}</li>{/each}</ul>
    {:else}
      <span class="bad">{t('cron.never')}</span>
    {/if}
  </div>
</fieldset>

<style>
  .cron { display: grid; gap: 8px; margin: 0; padding: 10px 12px 12px; border: 1px solid var(--line); border-radius: 10px; }
  legend { padding: 0 6px; color: var(--aqua); font-size: .86rem; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input, select { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .code { font-family: ui-monospace, "Cascadia Mono", Consolas, monospace; letter-spacing: .02em; }
  .hint { margin: 0; color: var(--muted); font-size: .8rem; }
  .bad { color: #ffbbaa; font-size: .84rem; }
  .preview ul { margin: 4px 0 0; padding-left: 18px; font-size: .84rem; }
</style>

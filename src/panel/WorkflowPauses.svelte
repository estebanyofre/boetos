<script lang="ts">
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import type { WorkflowPause } from '../shared/ipc.generated';
  import { t } from '../shared/i18n.svelte';
  import HumanAnswer from '../workflows/HumanAnswer.svelte';

  /** Tarjetas de las pausas `human.*` abiertas; se vuelven a leer con cada cambio de workflows. */
  let pauses = $state<WorkflowPause[]>([]);

  async function load() {
    try {
      pauses = (await invoke<WorkflowPause[]>('workflow_pauses')) ?? [];
    } catch {
      pauses = [];
    }
  }

  onMount(() => {
    if (!isTauri()) return;
    // Primero la suscripción y después la lectura, para no perder un cambio en el medio.
    const stop = listen('workflow_changed', () => void load());
    void stop.then(load);
    return () => void stop.then((unlisten) => unlisten());
  });
</script>

{#if pauses.length}
  <section class="pauses" aria-label={t('wf.pauses')} data-testid="panel:pauses">
    {#each pauses as pause (`${pause.step.run_id}/${pause.step.path}`)}
      <div>
        <p class="origin">{pause.workflow_name}</p>
        <HumanAnswer step={pause.step} />
      </div>
    {/each}
  </section>
{/if}

<style>
  .pauses { display: grid; gap: 8px; max-height: 55%; overflow-y: auto; flex: none; padding: 10px 14px; }
  .origin { margin: 0 0 4px; color: var(--muted); font-size: .78rem; }
  .pauses :global(.wf-human) { display: flex; flex-direction: column; gap: 6px; border: 1px solid var(--aqua); border-radius: 8px; padding: 10px; }
  .pauses :global(:is(h4, p)) { margin: 0; }
  .pauses :global(.wf-actions) { display: flex; flex-wrap: wrap; gap: 8px; }
  .pauses :global(.wf-group) { display: grid; gap: 6px; border: 0; padding: 0; margin: 0; }
  .pauses :global(label) { display: grid; gap: 4px; }
  .pauses :global(:is(input:not([type='checkbox']), select, textarea)) {
    width: 100%; color: var(--ink); background: var(--surface); border: 1px solid var(--outline);
    border-radius: 8px; padding: 8px; font: inherit;
  }
  .pauses :global(.wf-btn) { color: var(--ink); background: var(--raised); border: 1px solid var(--outline); border-radius: 8px; padding: 6px 12px; font: inherit; cursor: pointer; }
  .pauses :global(.wf-btn.danger) { color: var(--danger); }
  .pauses :global(.wf-error) { color: var(--danger); }
</style>

<script lang="ts">
  import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
  import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import { baseType, edgeLabel, lastSteps, paramLine } from './graph';

  /**
   * Vista de pasos: el mismo grafo como lista, operable con teclado y lector de
   * pantalla (cada paso es un botón con su estado en texto).
   */
  let { definition, catalog, steps, selected, onselect }: {
    definition: Workflow;
    catalog: Map<string, ComponentSpec>;
    steps: StepRecord[] | null;
    selected: string | null;
    onselect: (id: string | null) => void;
  } = $props();

  const last = $derived(steps ? lastSteps(steps) : null);
  const title = (kind: string) => catalog.get(baseType(kind))?.title ?? kind;
  const outgoing = (id: string) => definition.edges.filter((edge) => edge.from === id);
  const stateText = (id: string) => {
    if (!last) return '';
    const step = last.get(id);
    return step ? t(`wf.step.${step.state}` as MessageKey) : t('wf.step.idle');
  };
</script>

<div class="wf-steps" data-testid="wf:steps">
  <h3>{t('wf.triggers')}</h3>
  <ol aria-label={t('wf.triggers')}>
    {#each definition.triggers as trigger (trigger.id)}
      <li><span class="wf-step static"><strong>{title(trigger.type)}</strong> <small>{trigger.id} · {paramLine(trigger.params)}</small></span></li>
    {:else}
      <li class="muted">{t('wf.noTriggers')}</li>
    {/each}
  </ol>
  <h3>{t('wf.steps')}</h3>
  <ol aria-label={t('wf.steps')}>
    {#each definition.nodes as node, index (node.id)}
      <li>
        <button class="wf-step" class:on={selected === node.id} aria-pressed={selected === node.id}
          data-testid="wf:step:{node.id}" onclick={() => onselect(selected === node.id ? null : node.id)}>
          <span class="n">{index + 1}</span>
          <span class="body">
            <strong>{title(node.type)}</strong> <small>{node.id}</small>
            {#if paramLine(node.params)}<small class="line">{paramLine(node.params)}</small>{/if}
            {#if outgoing(node.id).length}
              <small class="line">→ {outgoing(node.id).map((edge) => `${edge.to}${edgeLabel(edge.port ?? 'out', edge.when) ? ` (${edgeLabel(edge.port ?? 'out', edge.when)})` : ''}`).join(', ')}</small>
            {/if}
          </span>
          {#if last}<span class="wf-chip" data-state={last.get(node.id)?.state ?? 'idle'}>{stateText(node.id)}</span>{/if}
        </button>
      </li>
    {:else}
      <li class="muted">{t('wf.noSteps')}</li>
    {/each}
  </ol>
</div>

<script lang="ts">
  import type { WorkflowSummaryView } from '../shared/ipc.generated';
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';

  /** Panel de permisos del workflow, siempre visible: lee, escribe, envía, riesgo y presupuesto. */
  let { summary, definition }: { summary: WorkflowSummaryView; definition: Workflow } = $props();
  const rows = $derived([
    ['wf.reads', summary.reads], ['wf.writes', summary.writes], ['wf.sends', summary.sends],
  ] as Array<[MessageKey, string[]]>);
</script>

<section class="wf-perms" aria-label={t('wf.perms')} data-testid="wf:perms">
  <h3>{t('wf.perms')}</h3>
  <p><span class="wf-risk" data-risk={summary.risk}>{t(`wf.risk.${summary.risk}` as MessageKey)}</span> <small>{summary.cost}</small></p>
  <dl>
    {#each rows as [label, items] (label)}
      <dt>{t(label)}</dt>
      <dd>{#if items.length}<ul>{#each items as item, index (index)}<li>{item}</li>{/each}</ul>{:else}<span class="muted">{t('wf.none')}</span>{/if}</dd>
    {/each}
    <dt>{t('wf.mcp')}</dt>
    <dd>{#if definition.permissions.mcp.length}<ul>{#each definition.permissions.mcp as tool, index (index)}<li>{tool}</li>{/each}</ul>{:else}<span class="muted">{t('wf.none')}</span>{/if}</dd>
    <dt>{t('wf.budget')}</dt>
    <dd>{definition.permissions.llm.max_tokens_per_run ?? '—'}</dd>
  </dl>
</section>

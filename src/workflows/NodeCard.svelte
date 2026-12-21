<script lang="ts">
  import { Handle, Position } from '@xyflow/svelte';
  import Icon, { type IconName } from '../shared/Icon.svelte';
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import type { FlowNodeData } from './graph';

  let { data, selected = false }: { data: FlowNodeData; selected?: boolean } = $props();

  const icons: Record<string, IconName> = {
    trigger: 'refresh', flow: 'workflow', data: 'edit', io: 'send', ai: 'brand',
    integration: 'plug', human: 'users', debug: 'listChecks', template: 'save',
  };
  const stateIcon: Record<string, IconName> = {
    completed: 'check', failed: 'close', running: 'refresh', skipped: 'back',
    simulated: 'question', reused: 'history', cancelled: 'ban',
  };
  const icon = $derived(icons[data.category] ?? 'workflow');
  const ports = $derived(data.sourcePorts);
  const many = $derived(ports.length > 1);
</script>

<div class="wf-node" class:selected class:idle={data.traced && data.status === 'idle'} data-status={data.status}
  data-risk={data.risk ?? ''} data-testid="wf:node:{data.nodeId}">
  {#if !data.isTrigger}<Handle type="target" position={Position.Left} />{/if}
  <header>
    <span class="wf-ico"><Icon name={icon} size={16} /></span>
    <strong>{data.title}</strong>
    {#if data.risk && data.risk !== 'read'}
      <span class="wf-risk" data-risk={data.risk} title={t(`wf.risk.${data.risk}` as MessageKey)}>
        {t(`wf.risk.${data.risk}` as MessageKey)}
      </span>
    {/if}
  </header>
  <p class="wf-type">{data.nodeId} · {data.type}</p>
  {#if data.line}<p class="wf-line">{data.line}</p>{/if}
  {#if data.traced}
    <p class="wf-state">
      {#if data.status === 'idle'}{t('wf.step.idle')}{:else}
        <Icon name={stateIcon[data.status] ?? 'check'} size={13} />{t(`wf.step.${data.status}` as MessageKey)}
      {/if}
    </p>
  {/if}
  {#each ports as port, index (port)}
    {#if many}<span class="wf-port" style="top:{58 + index * 22}px">{port}</span>{/if}
    <Handle id={port} type="source" position={Position.Right} style={many ? `top:${68 + index * 22}px` : ''} />
  {/each}
  {#if data.subWorkflow}<span class="wf-sub"><Icon name="forward" size={12} />{data.subWorkflow}</span>{/if}
</div>

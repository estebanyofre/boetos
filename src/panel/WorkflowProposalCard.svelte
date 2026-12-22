<script lang="ts">
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { ProposalBlock, ProposalButton, ProposalStatus } from '../shared/proposals';
  import ProposalCard from './ProposalCard.svelte';

  /**
   * Tarjeta de un workflow propuesto por el agente: reutiliza `ProposalCard`
   * (resumen, permisos y botones ya vienen generados desde la definición) y suma
   * el acceso a la ventana de workflows (open_workflows), con el id de la fila «Id».
   */
  let { block, status, disabled = false, onresolve }: {
    block: ProposalBlock;
    status?: ProposalStatus;
    disabled?: boolean;
    onresolve?: (decision: ProposalButton, secrets: Record<string, string>, assign: boolean) => Promise<boolean> | boolean;
  } = $props();

  const workflowId = $derived(block.rows.find((row) => row.label === 'Id')?.value ?? null);

  /** Abre la ventana de workflows en este workflow; un fallo del host no tumba el chat. */
  function openEditor() {
    if (!isTauri()) return;
    invoke('open_workflows', { workflowId: workflowId }).catch((error) => console.warn('workflows: no se pudo abrir la ventana', error));
  }
</script>

<div class="workflow-card">
  <ProposalCard {block} {status} {disabled} {onresolve} />
  <button type="button" class="open-editor" data-testid="workflow:open-editor" onclick={openEditor}>
    <Icon name="workflow" size={14} />
    <span>{t('proposal.viewInEditor')}</span>
  </button>
</div>

<style>
  .workflow-card { display: grid; gap: 6px; margin: 6px 0 2px; }
  .workflow-card :global(.pcard) { margin: 0; }
  .open-editor {
    justify-self: start; display: inline-flex; align-items: center; gap: 6px;
    background: none; border: 0; color: var(--aqua); cursor: pointer; text-decoration: underline;
    font: inherit; font-size: .82rem; padding: 2px 4px;
  }
</style>

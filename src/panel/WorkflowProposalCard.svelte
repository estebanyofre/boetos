<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { ProposalBlock, ProposalButton, ProposalStatus } from '../shared/proposals';
  import ProposalCard from './ProposalCard.svelte';

  /**
   * Tarjeta de un workflow propuesto por el agente: reutiliza `ProposalCard`
   * (resumen, permisos y botones ya vienen generados desde la definición) y suma
   * el acceso al editor. La ventana de workflows llega con TK #57; hasta entonces
   * el enlace queda deshabilitado para no prometer una navegación que no existe.
   */
  let { block, status, disabled = false, onresolve }: {
    block: ProposalBlock;
    status?: ProposalStatus;
    disabled?: boolean;
    onresolve?: (decision: ProposalButton, secrets: Record<string, string>, assign: boolean) => Promise<boolean> | boolean;
  } = $props();
</script>

<div class="workflow-card">
  <ProposalCard {block} {status} {disabled} {onresolve} />
  <button type="button" class="open-editor" disabled data-testid="workflow:open-editor"
    title={t('proposal.workflowEditorSoon')}>
    <Icon name="workflow" size={14} />
    <span>{t('proposal.viewInEditor')}</span>
  </button>
</div>

<style>
  .workflow-card { display: grid; gap: 6px; margin: 6px 0 2px; }
  .workflow-card :global(.pcard) { margin: 0; }
  .open-editor {
    justify-self: start; display: inline-flex; align-items: center; gap: 6px;
    background: none; border: 0; color: var(--aqua); cursor: not-allowed; opacity: .55;
    font: inherit; font-size: .82rem; padding: 2px 4px;
  }
</style>

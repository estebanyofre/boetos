<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { ChangeBlock } from '../shared/proposals';

  /** Aviso de un ajuste que el agente ya aplicó, con «Deshacer». `onundo` devuelve `true` si se deshizo. */
  let { block, onundo }: { block: ChangeBlock; onundo?: (changeId: string) => Promise<boolean> | boolean } = $props();
  let undone = $state(false);
  let failed = $state(false);
  let busy = $state(false);

  async function undo() {
    if (busy || undone || !onundo) return;
    busy = true;
    failed = false;
    try { undone = !!(await onundo(block.id)); failed = !undone; } finally { busy = false; }
  }
</script>

<div class="change" data-testid="proposal:change" role="note">
  <Icon name="check" size={14} />
  <span class="text"><strong>{block.title}</strong>: {block.from} → {block.to}</span>
  {#if undone}
    <span class="state">{t('proposal.undone')}</span>
  {:else if onundo}
    <button type="button" disabled={busy} onclick={undo} data-testid="proposal:undo">{t('proposal.undo')}</button>
    {#if failed}<span class="state" role="alert">{t('proposal.undoFailed')}</span>{/if}
  {/if}
</div>

<style>
  .change { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; max-width: 100%; margin: 4px 0; padding: 5px 10px; font-size: .82rem; color: var(--ink); background: color-mix(in srgb, var(--aqua) 8%, var(--field)); border: 1px solid color-mix(in srgb, var(--aqua) 22%, var(--line)); border-radius: 12px; }
  .text { min-width: 0; overflow-wrap: anywhere; }
  button { padding: 2px 10px; color: var(--ink); background: var(--raised); border: 1px solid var(--line); border-radius: 8px; }
  .state { color: var(--muted); }
</style>

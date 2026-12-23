<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { ApprovalLevel } from '../shared/ipc.generated';

  /**
   * Cuándo pide permiso el agente. Con `hint` explica al lado qué implica el nivel elegido;
   * Automático se destaca, porque ahí nadie revisa antes de que algo pase.
   */
  let { value, onchange, hint = false, testid = 'approval' }: {
    value: ApprovalLevel;
    onchange: (level: ApprovalLevel) => void;
    hint?: boolean;
    testid?: string;
  } = $props();

  const LEVELS: ApprovalLevel[] = ['manual', 'semi_automatic', 'automatic'];
</script>

<div class="approval" data-level={value}>
  <label title={t(`approval.${value}.help`)}>
    <Icon name="shield" size={13} />
    <span class="sr-only">{t('approval.label')}</span>
    <select {value} data-testid={testid} onchange={(event) => onchange(event.currentTarget.value as ApprovalLevel)}>
      {#each LEVELS as level (level)}<option value={level}>{t(`approval.${level}`)}</option>{/each}
    </select>
  </label>
  {#if hint}<span class="hint" data-testid={`${testid}-hint`}>{t(`approval.${value}.help`)}</span>{/if}
</div>

<style>
  .approval { display: flex; align-items: center; gap: 8px; min-width: 0; font-size: .78rem; color: var(--muted); }
  label { flex: none; display: inline-flex; align-items: center; gap: 4px; padding: 2px 4px 2px 8px; background: var(--field); border: 1px solid var(--line); border-radius: 999px; }
  label:focus-within { border-color: var(--aqua); }
  select { width: auto; padding: 2px; font: inherit; color: var(--ink); background: transparent; border: 0; outline: 0; cursor: pointer; }
  option { color: var(--ink); background: var(--base); }
  .hint { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  [data-level='automatic'] .hint { white-space: normal; }
  [data-level='automatic'] label { border-color: var(--warn, #e0a030); }
  [data-level='automatic'] label :global(svg), [data-level='automatic'] .hint { color: var(--warn, #e0a030); }
</style>

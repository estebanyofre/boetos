<script lang="ts">
  import type { Issue } from '../shared/workflow-ipc/Issue';
  import { t } from '../shared/i18n.svelte';
  import { importDefinition, validateDefinition } from './store.svelte';

  /** Importar una definición JSON: se valida contra el catálogo y se guarda como borrador. */
  let { onclose }: { onclose: () => void } = $props();
  let text = $state('');
  let issues = $state<Issue[]>([]);
  let parseError = $state('');
  let checked = $state(false);

  function parse(): { id: string } | null {
    try {
      const value = JSON.parse(text);
      if (value && typeof value === 'object' && typeof value.id === 'string') return value;
      parseError = t('wf.importNoId');
    } catch (error) {
      parseError = error instanceof Error ? error.message : String(error);
    }
    return null;
  }

  async function check() {
    parseError = '';
    checked = false;
    const value = parse();
    if (!value) return null;
    issues = await validateDefinition(value);
    checked = true;
    return value;
  }

  async function save() {
    const value = await check();
    if (!value || issues.length) return;
    await importDefinition(value);
    onclose();
  }
</script>

<div class="wf-dialog" data-testid="wf:import" role="group" aria-label={t('wf.importTitle')}>
  <h3>{t('wf.importTitle')}</h3>
  <p class="muted">{t('wf.importHelp')}</p>
  <textarea rows="12" spellcheck="false" aria-label={t('wf.importTitle')} bind:value={text} data-testid="wf:import-text"></textarea>
  {#if parseError}<p class="wf-error" role="alert">{parseError}</p>{/if}
  {#if checked && issues.length === 0}<p class="ok" role="status">{t('wf.valid')}</p>{/if}
  {#if issues.length}
    <ul class="wf-issues" role="alert" data-testid="wf:import-issues">
      {#each issues as issue (issue.path + issue.code)}<li><code>{issue.path}</code> {issue.message}</li>{/each}
    </ul>
  {/if}
  <div class="wf-actions">
    <button class="wf-btn" onclick={onclose}>{t('wf.close')}</button>
    <button class="wf-btn" onclick={() => void check()} data-testid="wf:import-check">{t('wf.validate')}</button>
    <button class="wf-btn primary" onclick={() => void save()} data-testid="wf:import-save">{t('wf.importSave')}</button>
  </div>
</div>

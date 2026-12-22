<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { untrack } from 'svelte';
  import { t } from '../shared/i18n.svelte';
  import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
  import { baseType } from './graph';
  import SchemaForm from './SchemaForm.svelte';

  /**
   * Una pausa `human.*` abierta: muestra la pregunta y manda la respuesta al
   * host, que la valida; si no sirve, la pausa sigue abierta y se ve el motivo.
   * El aviso de cambio del host quita esta tarjeta cuando el run sigue.
   */
  let { step }: { step: StepRecord } = $props();

  const input = $derived((step.input ?? {}) as Record<string, unknown>);
  const kind = $derived(baseType(step.node_type));
  const options = $derived(Array.isArray(input.options) ? input.options.map(String) : []);
  const original = untrack(() => (step.input as Record<string, unknown> | null)?.text);
  let form = $state<unknown>({});
  let text = $state(typeof original === 'string' ? original : '');
  let problem = $state('');
  let busy = $state(false);

  async function send(accept: boolean, value: unknown = null) {
    busy = true;
    problem = '';
    try {
      await invoke('workflow_answer', { runId: step.run_id, path: step.path, accept, value });
    } catch (error) {
      problem = String(error);
    } finally {
      busy = false;
    }
  }
</script>

<div class="wf-human" role="group" aria-label={String(input.title ?? step.node_id)} data-testid="wf:human:{step.path}">
  <h4>{String(input.title ?? step.node_id)}</h4>
  {#if input.message}<p>{String(input.message)}</p>{/if}
  {#if kind === 'human.form'}
    <SchemaForm schema={(input.schema ?? {}) as Record<string, unknown>} value={form} onchange={(next) => (form = next)} />
  {:else if kind === 'human.review_edit'}
    {#if typeof original === 'string'}
      <textarea rows="6" aria-label={t('wf.human.text')} bind:value={text} data-testid="wf:human-text"></textarea>
    {:else}
      <p class="muted">{t('wf.human.tooLong')}</p>
    {/if}
  {/if}
  <div class="wf-actions">
    {#if kind === 'human.choose'}
      {#each options as option (option)}
        <button class="wf-btn" disabled={busy} onclick={() => void send(true, option)}>{option}</button>
      {/each}
    {:else}
      <button class="wf-btn" disabled={busy} data-testid="wf:human-accept"
        onclick={() => void send(true, kind === 'human.form' ? form : kind === 'human.review_edit' && typeof original === 'string' ? text : null)}>
        {kind === 'human.form' ? t('wf.human.send') : t('wf.human.approve')}</button>
    {/if}
    <button class="wf-btn danger" disabled={busy} data-testid="wf:human-reject" onclick={() => void send(false)}>{t('wf.human.reject')}</button>
  </div>
  {#if problem}<p class="wf-error" role="alert">{problem}</p>{/if}
</div>

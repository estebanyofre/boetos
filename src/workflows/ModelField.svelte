<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import type { ChatModelView } from '../shared/ipc.generated';
  import { t } from '../shared/i18n.svelte';
  import ExpressionInput from './ExpressionInput.svelte';

  /**
   * Selector del modelo de un paso con los que ofrece el proveedor configurado.
   * La opción vacía es «el configurado» (no escribe el parámetro); un valor que
   * no esté en la lista se conserva. Sin proveedor o si el listado falla queda el
   * campo de texto. Se consulta al mostrarse, así sigue un cambio de proveedor.
   */
  let { value, label, suggestions, onchange }: {
    value: string;
    label: string;
    suggestions: string[];
    onchange: (next: string) => void;
  } = $props();

  let models = $state<ChatModelView[]>([]);
  let capped = $state(true);

  onMount(() => {
    void invoke<boolean>('workflow_output_cap').then((value) => { capped = value !== false; }).catch(() => {});
    void invoke<ChatModelView[]>('workflow_list_models')
      .then((list) => { models = list; })
      .catch(() => { models = []; });
  });
</script>

{#if models.length}
  <select aria-label={label} data-testid="wf:model-select" onchange={(event) => onchange(event.currentTarget.value)}>
    <option value="" selected={!value}>{t('wf.model.default')}</option>
    {#if value && !models.some((entry) => entry.id === value)}<option {value} selected>{value}</option>{/if}
    {#each models as entry (entry.id)}<option value={entry.id} selected={entry.id === value}>{entry.display_name ?? entry.id}</option>{/each}
  </select>
{:else}
  <ExpressionInput {value} {label} {suggestions} {onchange} testid="wf:input:model" />
{/if}
{#if !capped}<p class="cap" role="note" data-testid="wf:model-cap">{t('wf.model.noCap')}</p>{/if}

<style>
  .cap { margin: 4px 0 0; color: var(--muted); font-size: .76rem; }
</style>

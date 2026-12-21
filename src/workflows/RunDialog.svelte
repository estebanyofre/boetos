<script lang="ts">
  import { t } from '../shared/i18n.svelte';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';

  /** Formulario de entradas generado desde el JSON Schema `inputs` del workflow. */
  let { definition, onrun, oncancel }: {
    definition: Workflow;
    onrun: (inputs: Record<string, unknown>, dryRun: boolean) => void;
    oncancel: () => void;
  } = $props();

  interface Field { name: string; type: string; options: string[] | null; description: string; required: boolean }
  const schema = $derived((definition.inputs ?? {}) as { properties?: Record<string, Record<string, unknown>>; required?: string[] });
  const fields = $derived<Field[]>(
    Object.entries(schema.properties ?? {}).map(([name, spec]) => ({
      name,
      type: String(spec.type ?? 'string'),
      options: Array.isArray(spec.enum) ? spec.enum.map(String) : null,
      description: String(spec.description ?? ''),
      required: (schema.required ?? []).includes(name),
    })),
  );
  let values = $state<Record<string, string | boolean>>({});
  let dry = $state(false);
  $effect(() => {
    const defaults: Record<string, string | boolean> = {};
    for (const [name, spec] of Object.entries(schema.properties ?? {})) {
      const fallback = spec.default;
      defaults[name] = spec.type === 'boolean' ? fallback === true : fallback === undefined ? '' : String(fallback);
    }
    values = defaults;
  });

  function submit(event: SubmitEvent) {
    event.preventDefault();
    const inputs: Record<string, unknown> = {};
    for (const field of fields) {
      const raw = values[field.name];
      if (field.type === 'boolean') inputs[field.name] = raw === true;
      else if (raw === '' && !field.required) continue;
      else if (field.type === 'number' || field.type === 'integer') inputs[field.name] = Number(raw);
      else if (field.type === 'object' || field.type === 'array') inputs[field.name] = JSON.parse(String(raw || 'null'));
      else inputs[field.name] = raw;
    }
    onrun(inputs, dry);
  }
</script>

<form class="wf-dialog" onsubmit={submit} data-testid="wf:run-form" aria-label={t('wf.inputsTitle')}>
  <h3>{t('wf.inputsTitle')}</h3>
  {#each fields as field (field.name)}
    <label>
      <span>{field.name}{field.required ? ' *' : ''}</span>
      {#if field.type === 'boolean'}
        <input type="checkbox" bind:checked={values[field.name] as boolean} />
      {:else if field.options}
        <select bind:value={values[field.name] as string}>{#each field.options as option (option)}<option>{option}</option>{/each}</select>
      {:else if field.type === 'object' || field.type === 'array'}
        <textarea rows="3" bind:value={values[field.name] as string}></textarea>
      {:else}
        <input type={field.type === 'number' || field.type === 'integer' ? 'number' : 'text'} step="any"
          required={field.required} bind:value={values[field.name] as string} />
      {/if}
      {#if field.description}<small>{field.description}</small>{/if}
    </label>
  {:else}
    <p class="muted">{t('wf.noInputs')}</p>
  {/each}
  <label class="inline"><input type="checkbox" bind:checked={dry} /> <span>{t('wf.dryRun')}</span></label>
  <div class="wf-actions">
    <button type="button" class="wf-btn" onclick={oncancel}>{t('wf.close')}</button>
    <button type="submit" class="wf-btn primary" data-testid="wf:run-go">{t('wf.run')}</button>
  </div>
</form>

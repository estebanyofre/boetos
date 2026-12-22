<script lang="ts">
  import CronEditor from '../panel/CronEditor.svelte';
  import PathInput from '../panel/PathInput.svelte';
  import { t } from '../shared/i18n.svelte';
  import SchemaField from './SchemaField.svelte';
  import ExpressionInput from './ExpressionInput.svelte';
  import ModelField from './ModelField.svelte';

  type Schema = Record<string, unknown>;
  /**
   * Un campo generado desde un JSON Schema: texto, número, enum, booleano, objeto, lista, cron
   * (con su editor y vista previa) y rutas (con el explorador). Es recursivo para los objetos.
   * `set(ruta, valor)` recibe la ruta completa desde la raíz de los parámetros; `undefined` borra.
   */
  let { name, schema, value, path, set, expressions, suggestions }: {
    name: string;
    schema: Schema;
    value: unknown;
    path: string[];
    set: (path: string[], value: unknown) => void;
    expressions: string[];
    suggestions: string[];
  } = $props();

  const type = $derived(Array.isArray(schema.type) ? String(schema.type.find((x) => x !== 'null')) : String(schema.type ?? ''));
  const options = $derived(Array.isArray(schema.enum) ? schema.enum.map(String) : null);
  const key = $derived(path.join('.'));
  const isExpression = $derived(expressions.includes(key));
  const looksLikePath = $derived(/(^|_)(path|dir|folder|file)s?$/i.test(name));
  const multiline = $derived(/^(prompt|body|text|message|system|template)$/i.test(name) || schema.format === 'textarea');
  const label = $derived(String(schema.title ?? name));
  const properties = $derived((schema.properties ?? {}) as Record<string, Schema>);
  const required = $derived(Array.isArray(schema.required) ? (schema.required as string[]) : []);
  const itemSchema = $derived((schema.items ?? {}) as Schema);
  const list = $derived(Array.isArray(value) ? (value as unknown[]) : []);
  let cronOk = $state(false);
  let pathText = $state('');
  let cronText = $state('0 9 * * *');
  $effect(() => {
    cronText = String(value ?? '0 9 * * *');
  });
  $effect(() => {
    pathText = String(value ?? '');
  });
  let jsonText = $state('');
  let jsonBad = $state(false);
  $effect(() => {
    jsonText = value === undefined ? '' : JSON.stringify(value, null, 2);
    jsonBad = false;
  });

  function commitJson() {
    if (jsonText.trim() === '') return set(path, undefined);
    try {
      set(path, JSON.parse(jsonText));
      jsonBad = false;
    } catch {
      jsonBad = true;
    }
  }
</script>

{#if type === 'object' && Object.keys(properties).length}
  <fieldset class="wf-group" data-testid="wf:field:{key}">
    <legend>{label}</legend>
    {#each Object.entries(properties) as [childName, childSchema] (childName)}
      <SchemaField name={childName} schema={childSchema} value={(value as Record<string, unknown> | undefined)?.[childName]}
        path={[...path, childName]} {set} {expressions} {suggestions} />
    {/each}
  </fieldset>
{:else}
  <div class="wf-field" data-testid="wf:field:{key}">
    {#if type === 'boolean'}
      <label class="inline"><input type="checkbox" checked={value === true} onchange={(event) => set(path, event.currentTarget.checked)} />
        <span>{label}</span></label>
    {:else if name === 'cron' && type === 'string'}
      <span class="lbl">{label}</span>
      <CronEditor bind:value={cronText} bind:ok={cronOk} />
      <button type="button" class="wf-btn" disabled={!cronOk} data-testid="wf:cron-apply"
        onclick={() => set(path, cronText)}>{t('wf.cron.apply')}</button>
    {:else if schema.format === 'llm-model'}
      <span class="lbl">{label}</span>
      <ModelField value={String(value ?? '')} {label} {suggestions} onchange={(next) => set(path, next || undefined)} />
    {:else if options}
      <label><span class="lbl">{label}{required.includes(name) ? ' *' : ''}</span>
        <select value={String(value ?? '')} onchange={(event) => set(path, event.currentTarget.value || undefined)}>
          <option value=""></option>
          {#each options as option (option)}<option>{option}</option>{/each}
        </select></label>
    {:else if type === 'number' || type === 'integer'}
      <label><span class="lbl">{label}</span>
        <input type="number" step={type === 'integer' ? 1 : 'any'} value={value === undefined ? '' : String(value)}
          placeholder={schema.default === undefined ? '' : String(schema.default)}
          oninput={(event) => set(path, event.currentTarget.value === '' ? undefined : Number(event.currentTarget.value))} /></label>
    {:else if type === 'string' && looksLikePath}
      <span class="lbl">{label}</span>
      <PathInput bind:value={pathText} mode="file" testid="wf-path-{key}" title={label} onblur={() => set(path, pathText || undefined)} />
    {:else if type === 'string' || type === ''}
      {#if type === '' && schema.type === undefined && !isExpression && !multiline}
        <span class="lbl">{label}</span>
        <ExpressionInput value={typeof value === 'string' ? value : value === undefined ? '' : JSON.stringify(value)} {label}
          {suggestions} expression={isExpression} onchange={(next) => set(path, next === '' ? undefined : next)} testid="wf:input:{key}" />
      {:else}
        <span class="lbl">{label}{required.includes(name) ? ' *' : ''}</span>
        <ExpressionInput value={String(value ?? '')} {label} {suggestions} {multiline} expression={isExpression}
          onchange={(next) => set(path, next === '' ? undefined : next)} testid="wf:input:{key}" />
      {/if}
    {:else if type === 'array' && (itemSchema.type === 'string' || itemSchema.type === undefined)}
      <span class="lbl">{label}</span>
      <ul class="wf-list-field">
        {#each list as item, index (index)}
          <li>
            <input type="text" aria-label="{label} {index + 1}" value={String(item)}
              oninput={(event) => set(path, list.map((x, i) => (i === index ? event.currentTarget.value : x)))} />
            <button type="button" class="wf-btn" aria-label={t('wf.remove')} onclick={() => set(path, list.filter((_, i) => i !== index))}>×</button>
          </li>
        {/each}
      </ul>
      <button type="button" class="wf-btn" onclick={() => set(path, [...list, ''])}>{t('wf.add')}</button>
    {:else}
      <label><span class="lbl">{label} (JSON)</span>
        <textarea rows="3" spellcheck="false" bind:value={jsonText} onblur={commitJson} aria-invalid={jsonBad}></textarea></label>
      {#if jsonBad}<small class="wf-error" role="alert">{t('wf.json.bad')}</small>{/if}
    {/if}
    {#if schema.description}<small class="muted">{String(schema.description)}</small>{/if}
  </div>
{/if}

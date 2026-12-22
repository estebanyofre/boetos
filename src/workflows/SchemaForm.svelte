<script lang="ts">
  import { setPath } from './edit';
  import SchemaField from './SchemaField.svelte';

  /** Formulario de los parámetros de un componente, generado desde su `params_schema`. */
  let { schema, value, expressions = [], suggestions = [], onchange }: {
    schema: Record<string, unknown>;
    value: unknown;
    expressions?: string[];
    suggestions?: string[];
    onchange: (next: unknown) => void;
  } = $props();

  const properties = $derived((schema.properties ?? {}) as Record<string, Record<string, unknown>>);
  const set = (path: string[], next: unknown) => onchange(setPath(value, path, next));
</script>

<div class="wf-form" data-testid="wf:schema-form">
  {#each Object.entries(properties) as [name, child] (name)}
    <SchemaField {name} schema={child} value={(value as Record<string, unknown> | null | undefined)?.[name]} path={[name]} {set} {expressions} {suggestions} />
  {:else}
    <p class="muted">—</p>
  {/each}
</div>

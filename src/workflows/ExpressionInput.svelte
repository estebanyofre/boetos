<script lang="ts">
  import { t } from '../shared/i18n.svelte';
  import { resolvePath } from './edit';
  import { wf } from './store.svelte';
  import { preview } from './format';

  /**
   * Campo de texto con autocompletado de `nodes.*`, `inputs.*`, `vars.*` y `trigger.*` y una
   * vista previa del valor con la última traza elegida. Sirve para expresiones (`expression`:
   * todo el campo es una expresión) y para plantillas (`{{ … }}` dentro de un texto).
   */
  let { value = '', onchange, suggestions = [], multiline = false, expression = false, label, testid = 'wf:expr' }: {
    value?: string;
    onchange: (next: string) => void;
    suggestions?: string[];
    multiline?: boolean;
    expression?: boolean;
    label: string;
    testid?: string;
  } = $props();

  let field = $state<HTMLInputElement | HTMLTextAreaElement>();
  let caret = $state(0);
  let active = $state(0);
  let open = $state(false);
  const listId = `wf-sug-${Math.random().toString(36).slice(2, 8)}`;

  /** La palabra que se está escribiendo antes del cursor (`nodes.a.o`). */
  const token = $derived.by(() => /[A-Za-z_][\w.]*$/.exec(value.slice(0, caret))?.[0] ?? '');
  const matches = $derived(
    token.length === 0 ? [] : suggestions.filter((item) => item !== token && item.toLowerCase().includes(token.toLowerCase())).slice(0, 8),
  );

  function track() {
    caret = field?.selectionStart ?? value.length;
    open = true;
    active = 0;
  }

  function choose(item: string) {
    const start = caret - token.length;
    const next = value.slice(0, start) + item + value.slice(caret);
    onchange(next);
    open = false;
    queueMicrotask(() => {
      field?.focus();
      field?.setSelectionRange(start + item.length, start + item.length);
    });
  }

  function keydown(event: KeyboardEvent) {
    if (!open || matches.length === 0) return;
    if (event.key === 'ArrowDown') active = (active + 1) % matches.length;
    else if (event.key === 'ArrowUp') active = (active + matches.length - 1) % matches.length;
    else if (event.key === 'Enter' || event.key === 'Tab') choose(matches[active]);
    else if (event.key === 'Escape') open = false;
    else return;
    event.preventDefault();
  }

  /** Vista previa: solo si lo escrito es una ruta simple y hay una traza para resolverla. */
  const shown = $derived.by(() => {
    if (!wf.runDetail) return null;
    const inner = expression ? value : /\{\{\s*([\w.]+)\s*\}\}/.exec(value)?.[1];
    if (!inner || !/^[\w.]+$/.test(inner.trim())) return null;
    const nodes: Record<string, unknown> = {};
    for (const step of wf.runDetail.steps) if (step.path === step.node_id) nodes[step.node_id] = { output: step.output };
    const found = resolvePath(inner, { nodes, inputs: wf.runDetail.run.inputs, trigger: wf.runDetail.run.trigger });
    return found === undefined ? null : preview(found, 120);
  });
</script>

<div class="wf-expr">
  {#if multiline}
    <textarea bind:this={field} rows="3" aria-label={label} data-testid={testid} {value} spellcheck="false"
      role="combobox" aria-expanded={open && matches.length > 0} aria-controls={listId} aria-autocomplete="list"
      aria-activedescendant={open && matches.length ? `${listId}-${active}` : undefined}
      oninput={(event) => { onchange(event.currentTarget.value); track(); }} onkeydown={keydown} onkeyup={track} onclick={track}
      onblur={() => setTimeout(() => (open = false), 120)}></textarea>
  {:else}
    <input bind:this={field} type="text" aria-label={label} data-testid={testid} {value} spellcheck="false"
      role="combobox" aria-expanded={open && matches.length > 0} aria-controls={listId} aria-autocomplete="list"
      aria-activedescendant={open && matches.length ? `${listId}-${active}` : undefined}
      oninput={(event) => { onchange(event.currentTarget.value); track(); }} onkeydown={keydown} onkeyup={track} onclick={track}
      onblur={() => setTimeout(() => (open = false), 120)} />
  {/if}
  {#if open && matches.length}
    <ul id={listId} class="wf-sug" role="listbox" aria-label={t('wf.suggestions')}>
      {#each matches as item, index (item)}
        <li id="{listId}-{index}" role="option" aria-selected={index === active}>
          <button type="button" tabindex="-1" class:on={index === active} onmousedown={(event) => { event.preventDefault(); choose(item); }}>{item}</button>
        </li>
      {/each}
    </ul>
  {/if}
  {#if shown !== null}<small class="wf-live" data-testid="wf:expr-preview">{t('wf.preview')}: <code>{shown}</code></small>{/if}
</div>

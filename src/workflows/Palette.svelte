<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import { search } from './palette';
  import { wf } from './store.svelte';
  import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';

  /**
   * Paleta con búsqueda: la misma búsqueda que usa el agente (`workflow_manage` `search`), por
   * categorías. Con `from` (se soltó un cable en el vacío) muestra solo lo que se puede conectar
   * a un nodo (no disparadores). Enter inserta el resultado activo; Escape cierra.
   */
  let { from = null, oninsert, onclose }: {
    from?: string | null;
    oninsert: (spec: ComponentSpec) => void;
    onclose: () => void;
  } = $props();

  const categories = ['all', 'trigger', 'flow', 'data', 'io', 'ai', 'integration', 'human', 'debug'] as const;
  let query = $state('');
  let category = $state<(typeof categories)[number]>('all');
  let hits = $state<ComponentSpec[]>([]);
  let active = $state(0);
  let input = $state<HTMLInputElement>();
  let token = 0;

  $effect(() => {
    const mine = ++token;
    const wanted = category === 'all' ? null : category;
    void search(query, wanted).then((found) => {
      if (mine !== token) return;
      hits = found.filter((spec) => (from ? spec.category !== 'trigger' : true));
      active = 0;
    });
  });
  $effect(() => input?.focus());

  function keydown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') active = Math.min(hits.length - 1, active + 1);
    else if (event.key === 'ArrowUp') active = Math.max(0, active - 1);
    else if (event.key === 'Enter' && hits[active]) oninsert(hits[active]);
    else if (event.key === 'Escape') onclose();
    else return;
    event.preventDefault();
  }
</script>

<div class="wf-palette" role="dialog" aria-label={t('wf.palette')} data-testid="wf:palette">
  <header>
    <Icon name="plus" size={14} />
    <input bind:this={input} type="search" placeholder={t('wf.palette.search')} aria-label={t('wf.palette.search')} bind:value={query}
      onkeydown={keydown} data-testid="wf:palette-query" role="combobox" aria-expanded="true" aria-controls="wf-palette-list" />
    <button class="wf-btn" onclick={onclose} aria-label={t('wf.close')}>×</button>
  </header>
  <div class="wf-cats" role="group" aria-label={t('wf.palette.categories')}>
    {#each categories as option (option)}
      <button class="wf-chip-btn" aria-pressed={category === option} onclick={() => (category = option)}
        data-testid="wf:cat:{option}">{t(`wf.cat.${option}` as never)}</button>
    {/each}
  </div>
  <ul id="wf-palette-list" role="listbox" aria-label={t('wf.palette')}>
    {#each hits as spec, index (spec.type)}
      <li role="option" aria-selected={index === active}>
        <button class="wf-hit" class:on={index === active} data-testid="wf:hit:{spec.type}" onclick={() => oninsert(spec)}
          draggable="true" ondragstart={(event) => event.dataTransfer?.setData('application/x-boetos-component', spec.type)}>
          <strong>{spec.title}</strong>
          <small>{spec.type} · {t(`wf.risk.${spec.risk}` as never)}</small>
          <small class="muted">{spec.description}</small>
        </button>
      </li>
    {:else}
      <li class="muted">{wf.ready ? t('wf.palette.none') : ''}</li>
    {/each}
  </ul>
</div>

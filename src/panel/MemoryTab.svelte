<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { MemoryAction, MemoryBoard, MemoryView } from '../shared/ipc.generated';

  /** Abre en el chat la conversación de la que salió una memoria. */
  let { openConversation }: { openConversation?: (id: string) => void } = $props();

  const CATEGORIES = ['preference', 'fact', 'person', 'project', 'decision', 'procedure', 'other'] as const;
  const DAYS: number[] = [30, 90, 180, 365];
  const COLORS: Record<string, string> = {
    preference: '#7cf4d6', fact: '#8ab4ff', person: '#ffb86b', project: '#c39bff',
    decision: '#ff8fa3', procedure: '#f1e27a', other: '#9fb3bb',
  };

  let board = $state<MemoryBoard>({ items: [], links: [] });
  let filter = $state('');
  let adding = $state(false);
  let category = $state<string>('fact');
  let title = $state('');
  let content = $state('');
  let keep = $state('');
  let selected = $state<string>();
  let removing = $state<string>();
  let linkTo = $state('');
  let relation = $state('');
  let busy = $state(false);
  let error = $state('');

  const shown = $derived(board.items.filter((m) => !filter || m.category === filter));
  const byId = $derived(new Map(board.items.map((m) => [m.id, m])));
  const count = (c: string) => board.items.filter((m) => m.category === c).length;

  /** Ids con alguna relación: son los nodos del grafo. */
  const nodes = $derived.by(() => {
    const ids = new Set<string>();
    for (const l of board.links) { ids.add(l.from_id); ids.add(l.to_id); }
    if (selected) ids.add(selected);
    return board.items.filter((m) => ids.has(m.id));
  });
  const W = 640, H = 300;
  const place = $derived(new Map(nodes.map((m, i) => {
    const angle = (2 * Math.PI * i) / Math.max(nodes.length, 1) - Math.PI / 2;
    const single = nodes.length === 1;
    return [m.id, { x: single ? W / 2 : W / 2 + Math.cos(angle) * 240, y: single ? H / 2 : H / 2 + Math.sin(angle) * 110 }];
  })));
  const selectedItem = $derived(selected ? byId.get(selected) : undefined);
  const selectedLinks = $derived(board.links.filter((l) => l.from_id === selected || l.to_id === selected));

  /** Acorta la línea para que la flecha termine en el borde del nodo y no debajo de él. */
  function edge(a: { x: number; y: number }, b: { x: number; y: number }) {
    const dx = b.x - a.x, dy = b.y - a.y, len = Math.hypot(dx, dy) || 1, r = 18;
    return { x1: a.x + (dx / len) * r, y1: a.y + (dy / len) * r, x2: b.x - (dx / len) * (r + 2), y2: b.y - (dy / len) * (r + 2) };
  }

  onMount(() => { void act({ action: 'list' }); });

  /** Aplica una operación y toma el tablero vigente que devuelve el host. */
  async function act(request: MemoryAction): Promise<boolean> {
    busy = true;
    error = '';
    try {
      board = await invoke<MemoryBoard>('memory_manage', { request });
      if (selected && !byId.has(selected)) selected = undefined;
      return true;
    } catch (code) {
      error = String(code);
      return false;
    } finally {
      busy = false;
    }
  }

  async function add() {
    if (await act({ action: 'add', category, title, content, keep_days: keep ? Number(keep) : null })) {
      adding = false;
      title = content = '';
      keep = '';
    }
  }

  async function link() {
    if (!selected || !linkTo || !relation.trim()) return;
    if (await act({ action: 'link', from_id: selected, to_id: linkTo, relation })) { linkTo = ''; relation = ''; }
  }

  function life(memory: MemoryView): string {
    if (memory.expires_at === null) return t('memory.forever');
    return t('memory.expires', { at: new Date(memory.expires_at * 1000).toLocaleDateString() });
  }

  /** Días de vida configurados, para marcar la opción actual del selector. */
  const keepOf = (m: MemoryView) => m.expires_at === null ? '' : String(Math.round((m.expires_at - m.created_at) / 86400));
  const name = (id: string) => byId.get(id)?.title ?? id;
  const catName = (c: string) => lookup(`memory.cat.${c}`, {}, c);
</script>

<section class="memory" aria-label={t('tab.memory')}>
  <p class="help">{t('memory.lead')}</p>
  {#if error}<p role="alert" data-testid="memory-error">{lookup(`memory.err.${error}`, {}, t('profiles.error'))}</p>{/if}

  <div class="chips" role="group" aria-label={t('memory.filter')}>
    <button type="button" class="chip" aria-pressed={filter === ''} data-testid="memory-filter-all" onclick={() => filter = ''}>
      {t('memory.all')} <span>{board.items.length}</span>
    </button>
    {#each CATEGORIES as c (c)}
      <button type="button" class="chip" aria-pressed={filter === c} data-testid={`memory-filter-${c}`} onclick={() => filter = c}
        style={`--dot:${COLORS[c]}`}>
        <i></i>{catName(c)} <span>{count(c)}</span>
      </button>
    {/each}
  </div>

  {#if shown.length}
    <ul class="list" data-testid="memory-list">
      {#each shown as memory (memory.id)}
        <li data-selected={selected === memory.id} style={`--dot:${COLORS[memory.category] ?? COLORS.other}`}>
          <div class="head">
            <span class="badge"><i></i>{catName(memory.category)}</span>
            <strong>{memory.title}</strong>
            <span class="grow"></span>
            <Btn icon="share" label={t('memory.relations')} variant="outline" data-testid="memory-select"
              onclick={() => selected = selected === memory.id ? undefined : memory.id} />
            <Btn icon="trash" label={t('profiles.delete')} variant="danger" disabled={busy} data-testid="memory-delete" onclick={() => removing = memory.id} />
          </div>
          <p class="content">{memory.content}</p>
          <p class="meta">
            {memory.origin === 'agent' ? t('memory.byAgent') : t('memory.byYou')}{#if memory.expires_at !== null} · {life(memory)}{/if}
            <select aria-label={t('memory.keep')} data-testid="memory-keep" value={keepOf(memory)} disabled={busy}
              onchange={(e) => { const v = e.currentTarget.value; void act({ action: 'set_keep', id: memory.id, keep_days: v ? Number(v) : null }); }}>
              <option value="">{t('memory.forever')}</option>
              {#each DAYS as days (days)}
                <option value={String(days)}>{t('memory.days', { n: days })}</option>
              {/each}
              {#if keepOf(memory) && !DAYS.includes(Number(keepOf(memory)))}
                <option value={keepOf(memory)}>{t('memory.days', { n: Number(keepOf(memory)) })}</option>
              {/if}
            </select>
            {#if memory.source_conversation_id && openConversation}
              <button type="button" class="link" data-testid="memory-source" onclick={() => openConversation(memory.source_conversation_id!)}>
                <Icon name="history" size={14} /> {t('memory.source')}
              </button>
            {/if}
          </p>
          {#if removing === memory.id}
            <div class="row" role="group" aria-label={t('memory.removeAsk')}>
              <span>{t('memory.removeAsk')}</span>
              <Btn icon="check" label={t('profiles.delete')} variant="danger" data-testid="memory-delete-yes"
                onclick={async () => { if (await act({ action: 'remove', id: memory.id })) removing = undefined; }} />
              <Btn icon="close" label={t('profiles.cancel')} variant="outline" onclick={() => removing = undefined} />
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if !adding}
    <p class="help" data-testid="memory-empty">{t('memory.empty')}</p>
  {/if}

  {#if !adding}<div><Btn icon="plus" label={t('memory.new')} variant="solid" data-testid="memory-new" onclick={() => adding = true} /></div>{/if}

  {#if adding}
    <form onsubmit={(e) => { e.preventDefault(); void add(); }} data-testid="memory-form">
      <label>{t('memory.category')}
        <select bind:value={category} data-testid="memory-category">
          {#each CATEGORIES as c (c)}<option value={c}>{catName(c)}</option>{/each}
        </select>
      </label>
      <label>{t('memory.title')}<input required maxlength="120" bind:value={title} data-testid="memory-title" /></label>
      <label>{t('memory.content')}<textarea required rows="3" maxlength="4000" bind:value={content} data-testid="memory-content"></textarea></label>
      <label>{t('memory.keep')}
        <select bind:value={keep} data-testid="memory-form-keep">
          <option value="">{t('memory.forever')}</option>
          {#each DAYS as days (days)}<option value={String(days)}>{t('memory.days', { n: days })}</option>{/each}
        </select>
      </label>
      <p class="help">{t('memory.minLife')}</p>
      <div class="row">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy} data-testid="memory-save" />
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => adding = false} />
      </div>
    </form>
  {/if}

  <section class="graph" aria-label={t('memory.graph')}>
    <h2>{t('memory.graph')}</h2>
    {#if nodes.length}
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t('memory.graph')} data-testid="memory-graph">
        <defs>
          <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M0 0 10 5 0 10z" fill="#5f8794" />
          </marker>
        </defs>
        {#each board.links as l (l.from_id + l.to_id + l.relation)}
          {@const a = place.get(l.from_id)}
          {@const b = place.get(l.to_id)}
          {#if a && b}
            {@const e = edge(a, b)}
            <line x1={e.x1} y1={e.y1} x2={e.x2} y2={e.y2} stroke="#5f8794" stroke-width="1.5" marker-end="url(#arrow)" data-testid="memory-edge" />
            <text x={(a.x + b.x) / 2} y={(a.y + b.y) / 2 - 4} class="edge">{l.relation}</text>
          {/if}
        {/each}
        {#each nodes as m (m.id)}
          {@const p = place.get(m.id)}
          {#if p}
            <g class="node" data-selected={selected === m.id} role="button" tabindex="0" data-testid="memory-node"
              onclick={() => selected = m.id} onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') selected = m.id; }}>
              <circle cx={p.x} cy={p.y} r="16" fill={COLORS[m.category] ?? COLORS.other} />
              <text x={p.x} y={p.y + 32} text-anchor="middle">{m.title.length > 22 ? m.title.slice(0, 21) + '…' : m.title}</text>
            </g>
          {/if}
        {/each}
      </svg>
    {:else}
      <p class="help" data-testid="memory-graph-empty">{t('memory.graphEmpty')}</p>
    {/if}

    {#if selectedItem}
      <div class="relations" data-testid="memory-relations">
        <strong>{selectedItem.title}</strong>
        <ul>
          {#each selectedLinks as l (l.from_id + l.to_id + l.relation)}
            <li>
              {name(l.from_id)} <em>{l.relation}</em> {name(l.to_id)}
              <button type="button" class="link" aria-label={t('memory.unlink')} data-testid="memory-unlink"
                onclick={() => act({ action: 'unlink', from_id: l.from_id, to_id: l.to_id, relation: l.relation })}><Icon name="close" size={14} /></button>
            </li>
          {/each}
        </ul>
        <form class="inline" onsubmit={(e) => { e.preventDefault(); void link(); }}>
          <label>{t('memory.relatesTo')}
            <select bind:value={linkTo} data-testid="memory-link-to">
              <option value="">—</option>
              {#each board.items.filter((m) => m.id !== selected) as m (m.id)}<option value={m.id}>{m.title}</option>{/each}
            </select>
          </label>
          <label>{t('memory.relation')}<input maxlength="60" bind:value={relation} data-testid="memory-relation" placeholder={t('memory.relationHint')} /></label>
          <Btn icon="plus" label={t('memory.link')} variant="solid" disabled={busy || !linkTo || !relation.trim()} data-testid="memory-link" />
        </form>
      </div>
    {/if}
  </section>
</section>

<style>
  .memory { display: grid; gap: 10px; max-width: 680px; }
  .help { margin: 0; color: var(--muted); font-size: .8rem; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip { display: inline-flex; align-items: center; gap: 6px; padding: 4px 10px; border: 1px solid #3a5c66; border-radius: 999px; background: transparent; color: var(--muted); font-size: .8rem; }
  .chip[aria-pressed='true'] { color: var(--ink); background: #173a43; border-color: var(--aqua); }
  .chip i, .badge i { width: 8px; height: 8px; border-radius: 50%; background: var(--dot, #9fb3bb); display: inline-block; }
  .chip span { color: var(--muted); }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { padding: 10px 12px; border: 1px solid #28454f; border-left: 3px solid var(--dot); border-radius: 10px; background: #0f2a33; display: grid; gap: 6px; }
  .list li[data-selected='true'] { border-color: var(--aqua); }
  .head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .grow { flex: 1; }
  .badge { display: inline-flex; align-items: center; gap: 5px; font-size: .72rem; padding: 2px 8px; border-radius: 999px; background: #173540; color: var(--ink); }
  .content { margin: 0; font-size: .88rem; white-space: pre-wrap; }
  .meta { margin: 0; display: flex; flex-wrap: wrap; align-items: center; gap: 8px; color: var(--muted); font-size: .78rem; }
  .meta select { width: auto; padding: 2px 6px; font-size: .78rem; }
  .link { display: inline-flex; align-items: center; gap: 4px; padding: 2px 6px; border: 0; background: transparent; color: var(--aqua); font-size: .78rem; cursor: pointer; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  form { display: grid; gap: 10px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input, textarea, select { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid #3a5c66; border-radius: 8px; }
  textarea { resize: vertical; }
  .graph { display: grid; gap: 8px; margin-top: 6px; }
  h2 { margin: 0; font-size: 1rem; }
  svg { width: 100%; height: auto; background: #0b1f27; border: 1px solid #28454f; border-radius: 10px; }
  .edge { fill: #9fb3bb; font-size: 10px; text-anchor: middle; }
  .node { cursor: pointer; }
  .node text { fill: var(--ink); font-size: 11px; }
  .node[data-selected='true'] circle { stroke: #fff; stroke-width: 3; }
  .relations { display: grid; gap: 6px; padding: 10px 12px; border: 1px solid #28454f; border-radius: 10px; }
  .relations ul { margin: 0; padding-left: 18px; font-size: .84rem; }
  .relations em { color: var(--aqua); font-style: normal; }
  form.inline { grid-template-columns: 1fr 1fr auto; align-items: end; }
</style>

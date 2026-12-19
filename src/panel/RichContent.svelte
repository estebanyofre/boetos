<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import Markdown from '../shared/Markdown.svelte';
  import { splitToolNotes } from '../shared/tool-notes';

  /** Mensaje del agente: su texto en Markdown y, aparte, las herramientas que usó. */
  let { source, running = false }: { source: string; running?: boolean } = $props();
  const segments = $derived(splitToolNotes(source));
</script>

{#each segments as segment, index (index)}
  {#if segment.kind === 'tool'}
    <div class="tool-note" data-testid="tool-note" role="note">
      <Icon name={running && index === segments.length - 1 ? 'bolt' : 'terminal'} size={14} />
      <span>{segment.label}</span>
    </div>
  {:else}
    <div class="md"><Markdown source={segment.text}/></div>
  {/if}
{/each}

<style>
  .tool-note { display: inline-flex; align-items: center; gap: 6px; max-width: 100%; margin: 4px 0; padding: 3px 10px 3px 8px; color: var(--muted); font-size: .78rem; line-height: 1.3; background: rgba(120, 220, 230, .08); border: 1px solid rgba(120, 220, 230, .22); border-radius: 999px; user-select: none; }
  .tool-note span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tool-note :global(svg) { flex: none; color: var(--aqua); }
</style>

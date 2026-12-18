<script lang="ts">
  import { parseMarkdown, type Inline } from './markdown';

  let { source }: { source: string } = $props();
  let blocks = $derived(parseMarkdown(source));
</script>

{#snippet inline(parts: Inline[])}
  {#each parts as part, index (index)}
    {#if part.kind === 'code'}<code>{part.text}</code>
    {:else if part.kind === 'strong'}<strong>{part.text}</strong>
    {:else if part.kind === 'em'}<em>{part.text}</em>
    {:else}{part.text}{/if}
  {/each}
{/snippet}

<div class="markdown">
  {#each blocks as block, index (index)}
    {#if block.kind === 'p'}
      <p>{@render inline(block.inline)}</p>
    {:else if block.kind === 'h'}
      <svelte:element this={`h${block.level}`}>{@render inline(block.inline)}</svelte:element>
    {:else if block.kind === 'list'}
      {#if block.ordered}
        <ol>{#each block.items as item, i (i)}<li>{@render inline(item)}</li>{/each}</ol>
      {:else}
        <ul>{#each block.items as item, i (i)}<li>{@render inline(item)}</li>{/each}</ul>
      {/if}
    {:else}
      <pre><code>{block.text}</code></pre>
    {/if}
  {/each}
</div>

<style>
  .markdown :global(p), .markdown :global(ul), .markdown :global(ol), .markdown :global(pre) { margin: 0 0 .6em; }
  .markdown :global(h3), .markdown :global(h4), .markdown :global(h5) { margin: .8em 0 .3em; font-size: .95rem; }
  .markdown :global(pre) { overflow-x: auto; padding: 8px 10px; background: #0a1a22; border-radius: 6px; }
  .markdown :global(code) { font-family: ui-monospace, Consolas, monospace; font-size: .85em; }
  .markdown { overflow-wrap: anywhere; }
</style>

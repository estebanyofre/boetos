<script lang="ts">
  import { decodeEntities, growingParser, isClosedFence, type MarkedToken, type Token, type Tokens } from './markdown';
  import MermaidDiagram from './MermaidDiagram.svelte';
  import CopyButton from './CopyButton.svelte';
  import { t } from './i18n.svelte';

  let { source, copyCode = false }: { source: string; copyCode?: boolean } = $props();
  const parse = growingParser();
  let blocks = $derived(parse(source));

  /** El enlace no se puede abrir (modelo de seguridad): se muestra su destino como texto. */
  function destination(token: Tokens.Link | Tokens.Image): string {
    const shown = token.href === token.text || token.href === `http://${token.text}` || token.href === `mailto:${token.text}`;
    return shown ? '' : ` (${token.href})`;
  }
</script>

{#snippet inline(tokens: Token[])}
  {#each tokens as part, index (index)}
    {const token = $derived(part as MarkedToken)}
    {#if token.type === 'codespan'}<code>{token.text}</code>
    {:else if token.type === 'strong'}<strong>{@render inline(token.tokens)}</strong>
    {:else if token.type === 'em'}<em>{@render inline(token.tokens)}</em>
    {:else if token.type === 'del'}<del>{@render inline(token.tokens)}</del>
    {:else if token.type === 'br'}<br />
    {:else if token.type === 'checkbox'}<input type="checkbox" checked={token.checked} disabled />{' '}
    {:else if token.type === 'link' || token.type === 'image'}<span class="link">{decodeEntities(token.text)}</span>{destination(token)}
    {:else if token.type === 'html'}{token.raw}
    {:else if token.type === 'text' && token.tokens}{@render inline(token.tokens)}
    {:else if token.type === 'escape'}{token.text}
    {:else}{decodeEntities('text' in token ? token.text : token.raw)}{/if}
  {/each}
{/snippet}

{#snippet block(tokens: Token[])}
  {#each tokens as part, index (index)}
    {const token = $derived(part as MarkedToken)}
    {#if token.type === 'paragraph'}
      <p>{@render inline(token.tokens)}</p>
    {:else if token.type === 'text'}
      <!-- Ítems de una lista compacta: su texto va sin párrafo. -->
      {@render inline([token])}
    {:else if token.type === 'checkbox'}
      {@render inline([token])}
    {:else if token.type === 'heading'}
      <svelte:element this={`h${Math.min(5, token.depth + 2)}`}>{@render inline(token.tokens)}</svelte:element>
    {:else if token.type === 'code'}
      <div class="code-block">
        {#if copyCode && !token.lang?.trim().toLowerCase().startsWith('boetos-')}
          <CopyButton label={t('copy.code')} text={() => token.text} />
        {/if}
        {#if token.lang?.trim().toLowerCase() === 'mermaid' && isClosedFence(token.raw)}
          <MermaidDiagram code={token.text} />
        {:else}
          <pre><code>{token.text}</code></pre>
        {/if}
      </div>
    {:else if token.type === 'list'}
      <svelte:element this={token.ordered ? 'ol' : 'ul'} start={token.ordered ? token.start || 1 : undefined}>
        {#each token.items as item, i (i)}
          <li class={{ task: item.task }}>{@render block(item.tokens)}</li>
        {/each}
      </svelte:element>
    {:else if token.type === 'blockquote'}
      <blockquote>{@render block(token.tokens)}</blockquote>
    {:else if token.type === 'table'}
      <div class="table">
        <table>
          <thead>
            <tr>{#each token.header as cell, i (i)}<th style:text-align={cell.align}>{@render inline(cell.tokens)}</th>{/each}</tr>
          </thead>
          <tbody>
            {#each token.rows as row, r (r)}
              <tr>{#each row as cell, i (i)}<td style:text-align={cell.align}>{@render inline(cell.tokens)}</td>{/each}</tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if token.type === 'hr'}
      <hr />
    {:else if token.type === 'html'}
      <p class="raw">{token.raw.trimEnd()}</p>
    {/if}
  {/each}
{/snippet}

<div class="markdown">{@render block(blocks)}</div>

<style>
  /* El chat usa `pre-wrap`; aquí los saltos de línea los decide el Markdown. */
  .markdown { min-width: 0; white-space: normal; overflow-wrap: anywhere; }
  .markdown :global(:is(p, ul, ol, .code-block, blockquote, .table)) { margin: 0 0 .6em; }
  .markdown > :global(:last-child) { margin-bottom: 0; }
  .markdown :global(:is(h3, h4, h5)) { margin: .8em 0 .3em; font-size: .95rem; }
  .markdown :global(li > :is(p, ul, ol)) { margin: .2em 0; }
  .markdown :global(li.task) { list-style: none; }
  .markdown :global(pre) { margin: 0; overflow-x: auto; padding: 8px 10px; background: var(--base); border-radius: 6px; white-space: pre; }
  .markdown :global(code) { font-family: ui-monospace, Consolas, monospace; font-size: .85em; }
  .markdown :global(blockquote) { padding-left: 10px; border-left: 3px solid var(--outline); color: var(--muted); }
  .markdown :global(hr) { border: 0; border-top: 1px solid var(--line); margin: .8em 0; }
  .markdown :global(.table) { overflow-x: auto; }
  .markdown :global(table) { border-collapse: collapse; font-size: .9em; overflow-wrap: normal; }
  .markdown :global(:is(th, td)) { border: 1px solid var(--line); padding: 4px 8px; text-align: left; vertical-align: top; }
  .markdown :global(th) { background: var(--raised); }
  .markdown :global(.link) { text-decoration: underline; text-underline-offset: 2px; }
  .markdown :global(.raw) { white-space: pre-wrap; }
</style>

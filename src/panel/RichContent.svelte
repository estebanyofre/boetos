<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import Markdown from '../shared/Markdown.svelte';
  import { splitBlocks, type AnswerBlock, type BlockStatus, type QuestionBlock } from '../shared/questions';
  import { splitToolNotes, type Segment } from '../shared/tool-notes';
  import QuestionFlow from './QuestionFlow.svelte';

  /**
   * Mensaje del agente: su texto en Markdown, aparte las herramientas que usó y, si preguntó,
   * el bloque de preguntas interactivo. `statusOf` dice si un bloque ya se respondió o se
   * descartó; `onanswer` envía las respuestas (devuelve `true` si salieron); `running` marca
   * el borrador en vivo, que no se puede contestar todavía.
   */
  let { source, running = false, statusOf, onanswer }: {
    source: string;
    running?: boolean;
    statusOf?: (blockId: string) => BlockStatus | undefined;
    onanswer?: (answers: AnswerBlock) => Promise<boolean> | boolean;
  } = $props();

  type Part = Segment | { kind: 'questions'; block: QuestionBlock };
  const segments = $derived(splitBlocks(source).flatMap((part): Part[] =>
    typeof part === 'string' ? splitToolNotes(part) : part.kind === 'questions' ? [part] : []));
</script>

{#each segments as segment, index (index)}
  {#if segment.kind === 'tool'}
    <div class="tool-note" data-testid="tool-note" role="note">
      <Icon name={running && index === segments.length - 1 ? 'bolt' : 'terminal'} size={14} />
      <span>{segment.label}</span>
    </div>
  {:else if segment.kind === 'questions'}
    <QuestionFlow block={segment.block} status={statusOf?.(segment.block.id)} disabled={running || !onanswer} onsubmit={onanswer} />
  {:else}
    <div class="md"><Markdown source={segment.text}/></div>
  {/if}
{/each}

<style>
  .tool-note { display: inline-flex; align-items: center; gap: 6px; max-width: 100%; margin: 4px 0; padding: 3px 10px 3px 8px; color: var(--muted); font-size: .78rem; line-height: 1.3; background: rgba(120, 220, 230, .08); border: 1px solid rgba(120, 220, 230, .22); border-radius: 999px; user-select: none; }
  .tool-note span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tool-note :global(svg) { flex: none; color: var(--aqua); }
</style>

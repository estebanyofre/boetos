<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { AnswerBlock } from '../shared/questions';

  /** Mensaje de la persona con las respuestas a un bloque de preguntas: un resumen desplegable, nunca el JSON. */
  let { answers }: { answers: AnswerBlock } = $props();
  const count = $derived(answers.answers.length);
</script>

<details class="answer-card" data-testid="ask:answer-card">
  <summary>
    <Icon name="check" size={14} />
    <span>{count === 1 ? t('ask.sentOne') : t('ask.sentMany', { count })}</span>
  </summary>
  <ol>
    {#each answers.answers as answer (answer.id)}
      <li>
        <span class="q">{answer.question}</span>
        <span class="a">{[...answer.selected, ...(answer.other ? [`«${answer.other}»`] : [])].join(' · ') || t('ask.noAnswer')}</span>
      </li>
    {/each}
  </ol>
</details>

<style>
  .answer-card { max-width: min(85%, 60ch); padding: 8px 12px; background: var(--raised); border-radius: 14px 14px 4px 14px; }
  summary { display: flex; align-items: center; gap: 6px; cursor: pointer; font-size: .88rem; font-weight: 600; list-style: none; }
  summary::-webkit-details-marker { display: none; }
  summary :global(svg) { color: var(--aqua); flex: none; }
  summary::after { content: '▾'; margin-left: 4px; color: var(--muted); font-size: .8em; transition: transform var(--motion-fast, 150ms); }
  details[open] summary::after { transform: rotate(180deg); }
  ol { list-style: none; margin: 8px 0 2px; padding: 0; display: grid; gap: 6px; }
  li { display: grid; gap: 1px; }
  .q { color: var(--muted); font-size: .8rem; overflow-wrap: anywhere; }
  .a { font-size: .86rem; overflow-wrap: anywhere; }
  @media (prefers-reduced-motion: reduce) { summary::after { transition: none; } }
</style>

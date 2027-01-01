<script lang="ts">
  import type { BriefingCard } from './questions';

  /** Las tarjetas del resumen. Los textos llegan traducidos: cada app tiene los suyos. */
  let { cards, tokens, labels, onreact, onfollow, onopen }: {
    cards: BriefingCard[];
    tokens: number;
    labels: { useful: string; useless: string; follow: string; open: string; tokens: string };
    /** Ausente donde no se guardan reacciones. */
    onreact?: (topic: string, liked: boolean) => void;
    onfollow?: (title: string) => void;
    onopen?: (chat: string) => void;
  } = $props();

  let reacted = $state<Record<number, boolean>>({});

  function react(index: number, topic: string, liked: boolean) {
    reacted[index] = liked;
    onreact?.(topic, liked);
  }
</script>

<ul class="briefing" data-testid="briefing-cards">
  {#each cards as card, index (index)}
    <li>
      <strong>{card.title}</strong>
      {#if card.body}<p>{card.body}</p>{/if}
      <small>{card.origin}</small>
      <div class="actions">
        {#if onreact && card.topic}
          <button type="button" aria-pressed={reacted[index] === true} onclick={() => react(index, card.topic, true)}>{labels.useful}</button>
          <button type="button" aria-pressed={reacted[index] === false} onclick={() => react(index, card.topic, false)}>{labels.useless}</button>
        {/if}
        {#if onfollow}<button type="button" onclick={() => onfollow(card.title)}>{labels.follow}</button>{/if}
        {#if onopen && card.chat}<button type="button" onclick={() => onopen(card.chat!)}>{labels.open}</button>{/if}
      </div>
    </li>
  {/each}
</ul>
<small>{labels.tokens}: {tokens}</small>

<style>
  .briefing { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: .5rem; }
  li { border: 1px solid var(--line, currentColor); border-radius: .5rem; padding: .5rem .6rem; overflow-wrap: anywhere; }
  p { margin: .25rem 0; }
  small { opacity: .75; }
  .actions { display: flex; flex-wrap: wrap; gap: .4rem; margin-top: .35rem; }
  button[aria-pressed='true'] { font-weight: 700; text-decoration: underline; }
</style>

<script lang="ts">
  import type { ChatMemorySource } from './questions';

  /** Renders recovered text literally; onopen can navigate to a live source chat. */
  let { sources, label, external, unknownDate, onopen }: {
    sources: ChatMemorySource[];
    label: string;
    external: string;
    unknownDate: string;
    onopen?: (chat: string, message: string) => void;
  } = $props();
</script>

<details data-testid="chat-memory:sources">
  <summary>{label}</summary>
  <ul>
    {#each sources as source (source.message_id)}
      <li>
        {#if onopen}
          <button type="button" class="reply-version" onclick={() => onopen?.(source.conversation_id, source.message_id)}>{source.title}</button>
        {:else}
          <strong>{source.title}</strong>
        {/if}
        <span> · {source.created_at?.slice(0, 10) ?? unknownDate}</span>
        {#if source.external}<span> · {external}</span>{/if}
        <blockquote>{source.excerpt}</blockquote>
      </li>
    {/each}
  </ul>
</details>

<style>
  details { margin: .5em 0; }
  summary { cursor: pointer; }
  ul { padding-inline-start: 1.25em; }
  blockquote { margin: .25em 0 .6em; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>

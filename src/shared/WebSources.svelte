<script lang="ts">
  let { urls, title }: { urls: string[]; title: string } = $props();
</script>

<div class="web-sources" data-testid="web-sources">
  <strong>{title}</strong>
  <ul aria-label={title}>
    {#each urls as url (url)}
      <li>{url}</li>
    {/each}
  </ul>
</div>

<style>
  .web-sources { margin-block: .5rem; overflow-wrap: anywhere; user-select: text; }
  ul { margin-block: .25rem 0; padding-inline-start: 1.25rem; }
</style>

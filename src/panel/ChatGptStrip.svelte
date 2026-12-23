<script lang="ts">
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';
  import { chatgpt, openUsage, refreshChatGpt } from './chatgpt.svelte';

  /**
   * Recordatorio junto al compositor de que se está usando el plan de ChatGPT, con el acceso a
   * su consumo. `failure` es el último error del chat: al cambiar se vuelve a leer la sesión.
   */
  let { failure = null }: { failure?: unknown } = $props();

  onMount(() => { void refreshChatGpt(); });
  $effect(() => { if (failure) void refreshChatGpt(); });
</script>

{#if chatgpt.selected && chatgpt.view?.connected && chatgpt.view.plan_enabled}
  <p data-testid="panel:chatgpt-strip">
    <span>{t('chatgpt.usingPlan')}</span>
    <button type="button" data-testid="panel:chatgpt-usage" onclick={openUsage}>{t('chatgpt.usage')}</button>
  </p>
{/if}

<style>
  p { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 6px; margin: 0; padding: 2px 10px; color: var(--muted); font-size: .76rem; }
  button { padding: 0; color: var(--aqua); background: none; border: 0; font: inherit; cursor: pointer; text-decoration: underline; }
</style>

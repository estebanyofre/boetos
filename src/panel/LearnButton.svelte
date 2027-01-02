<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { LessonView } from '../shared/ipc.generated';

  let { conversationId }: { conversationId: string } = $props();
  let busy = $state(false);
  let result = $state<'' | 'saved' | 'nothing' | 'external' | 'failed'>('');

  async function learn() {
    busy = true;
    result = '';
    try {
      const view = await invoke<LessonView>('lessons', { request: { op: 'learn', conversation_id: conversationId } });
      result = (view.result ?? 'failed') as typeof result;
    } catch {
      result = 'failed';
    } finally {
      busy = false;
    }
  }
</script>

<div>
  <button type="button" class="link" disabled={busy} onclick={() => void learn()}>{t(busy ? 'lesson.working' : 'lesson.button')}</button>
  {#if result}<span role="status">{t(`lesson.result.${result}`)}</span>{/if}
</div>

<style>
  div { padding: 0 .75rem; flex: none; font-size: .86rem; }
  .link { background: none; border: 0; padding: 0; color: var(--aqua); cursor: pointer; font: inherit; }
</style>

<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { Lesson } from '../shared/questions';

  let { lesson }: { lesson: Lesson } = $props();
  let done = $state<'' | 'approved' | 'undone' | 'failed'>('');

  async function run(request: Record<string, unknown>, result: 'approved' | 'undone') {
    try {
      await invoke('lessons', { request });
      done = result;
    } catch {
      done = 'failed';
    }
  }
</script>

<div class="lesson" data-testid="lesson-card">
  <p><strong>{t('lesson.learned')}: {lesson.name}</strong></p>
  <p class="text">{lesson.instructions}</p>
  {#if done}<p role="status">{t(`lesson.${done}`)}</p>
  {:else if lesson.pending}<p>{t('lesson.pending')}</p>{/if}
  {#if done !== 'undone'}
    <div class="buttons">
      {#if lesson.pending && done !== 'approved'}
        <button type="button" class="reply-version" onclick={() => run({ op: 'approve', skill: lesson.skill }, 'approved')}>{t('lesson.approve')}</button>
      {/if}
      <button type="button" class="reply-version" onclick={() => run({ op: 'undo', skill: lesson.skill, previous: lesson.previous }, 'undone')}>{t('lesson.undo')}</button>
    </div>
  {/if}
</div>

<style>
  .lesson { border: 1px solid var(--line); border-radius: .5rem; padding: .5rem .6rem; }
  p { margin: .25rem 0; }
  .text { white-space: pre-wrap; overflow-wrap: anywhere; }
  .buttons { display: flex; gap: .4rem; }
</style>

<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';
  import type { LessonSettings, LessonView } from '../shared/ipc.generated';

  let settings = $state<LessonSettings | null>(null);

  async function send(request: Record<string, unknown>) {
    try {
      settings = (await invoke<LessonView>('lessons', { request })).settings;
    } catch { /* queda como estaba */ }
  }

  onMount(() => void send({ op: 'get' }));
  const save = () => send({ op: 'save', settings });
</script>

{#if settings}
  <fieldset data-testid="lesson-settings">
    <label><input type="checkbox" bind:checked={settings.review} onchange={save} />{t('lesson.review')}</label>
    <label><input type="checkbox" bind:checked={settings.auto_approve} onchange={save} />{t('lesson.auto')}</label>
    <label>{t('lesson.cap')}<input type="number" min="1000" max="500000" step="1000" bind:value={settings.daily_tokens} onchange={save} /></label>
    <small>{t('lesson.help')}</small>
  </fieldset>
{/if}

<style>
  fieldset { display: flex; flex-direction: column; gap: .35rem; border: 1px solid var(--line); border-radius: 8px; }
  small { color: var(--muted); }
</style>

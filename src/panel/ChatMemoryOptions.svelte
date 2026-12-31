<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { ChatMemoryView } from '../shared/ipc.generated';

  let { conversationId }: { conversationId: string } = $props();
  let info = $state<ChatMemoryView | null>(null);
  let busy = $state(false);
  let error = $state(false);

  /** Refreshes the option and the latest saved digest on opening the disclosure. */
  async function load() {
    busy = true;
    error = false;
    try {
      info = await invoke<ChatMemoryView>('get_chat_memory', { conversationId });
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }

  /** Excludes or restores this chat; the displayed value changes after commit. */
  async function change(input: HTMLInputElement) {
    if (!info) return;
    const excluded = input.checked;
    input.checked = info.excluded;
    busy = true;
    error = false;
    try {
      await invoke('set_chat_memory_excluded', { conversationId, excluded });
      info.excluded = excluded;
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }
</script>

<details ontoggle={(event) => { if (event.currentTarget.open && !busy) void load(); }}>
  <summary>{t('chatMemory.options')}</summary>
  {#if info}
    <label>
      <input type="checkbox" checked={info.excluded} disabled={busy}
        onchange={(event) => void change(event.currentTarget)} />
      {t('chatMemory.exclude')}
    </label>
    <p><strong>{t('chatMemory.summary')}</strong></p>
    <p class="summary">{info.summary ?? t('chatMemory.noSummary')}</p>
  {/if}
  {#if error}<p role="alert">{t('chatMemory.error')}</p>{/if}
</details>

<style>
  details { padding: 0 .75rem; flex: none; max-block-size: 14rem; overflow: auto; }
  summary { cursor: pointer; }
  p { margin: .4rem 0; }
  .summary { white-space: pre-wrap; overflow-wrap: anywhere; }
</style>

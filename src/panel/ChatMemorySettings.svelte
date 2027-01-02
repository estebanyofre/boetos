<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '../shared/i18n.svelte';

  const cloudKey = 'chat_memory.allow_cloud';
  let local = $state(false);
  let cloud = $state(false);
  let ready = $state(false);
  let busy = $state(false);
  let error = $state(false);

  onMount(async () => {
    try {
      const [enabled, settings] = await Promise.all([
        invoke<boolean>('chat_embedding_enabled'),
        invoke<Record<string, unknown>>('ui_settings_get'),
      ]);
      local = enabled;
      cloud = settings[cloudKey] === true;
      ready = true;
    } catch {
      error = true;
    }
  });

  /** Applies the person's model toggle; a failed download keeps word search. */
  async function changeModel() {
    busy = true;
    error = false;
    try {
      await invoke('set_chat_embedding', { enabled: !local });
      local = !local;
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }

  /** Persists the explicit cloud choice before reflecting it in the checkbox. */
  async function changeCloud(input: HTMLInputElement) {
    const checked = input.checked;
    input.checked = cloud;
    busy = true;
    error = false;
    try {
      const settings = await invoke<Record<string, unknown>>('ui_settings_set', { patch: { [cloudKey]: checked } });
      cloud = settings[cloudKey] === true;
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }
</script>

<section aria-labelledby="chat-memory-settings">
  <h3 id="chat-memory-settings">{t('chatMemory.title')}</h3>
  <p>{t('chatMemory.help')}</p>
  <button type="button" class="reply-version" disabled={!ready || busy} onclick={changeModel}>
    {t(local ? 'chatMemory.disable' : 'chatMemory.download')}
  </button>
  <label>
    <input type="checkbox" checked={cloud} disabled={!ready || busy}
      onchange={(event) => void changeCloud(event.currentTarget)} />
    {t('chatMemory.allowCloud')}
  </label>
  <p role="status">{error ? t('chatMemory.error') : busy ? t('chatMemory.working') : ''}</p>
</section>

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, p { margin: 0; }
</style>

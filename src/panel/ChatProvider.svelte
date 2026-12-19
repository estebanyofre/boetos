<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import type { ChatConfig, ChatConfigView, ChatModelView, ChatProviderKind } from '../shared/ipc.generated';
  import { lookup, t } from '../shared/i18n.svelte';
  import { errorCode } from './task-api';

  const kinds: ChatProviderKind[] = ['open_ai', 'anthropic', 'gemini', 'ollama', 'compatible'];

  let kind = $state<ChatProviderKind>('open_ai');
  let baseUrl = $state('');
  let model = $state('');
  let secret = $state('');
  let saved = $state(false);
  let models = $state<ChatModelView[]>([]);
  let message = $state('');
  let error = $state('');
  let busy = $state(false);

  const config = (): ChatConfig => ({ kind, base_url: baseUrl, model });

  function fail(failure: unknown) {
    message = '';
    error = lookup(`error.${errorCode(failure) ?? 'unknown'}`, undefined, t('error.unknown'));
  }

  function apply(view: ChatConfigView) {
    saved = view.credential_saved;
    if (view.config) ({ kind, base_url: baseUrl, model } = view.config);
  }

  onMount(() => {
    void invoke<ChatConfigView>('chat_get_config').then(apply).catch(fail);
  });

  async function loadModels() {
    if (busy) return;
    busy = true;
    error = message = '';
    try {
      // Si hay una clave nueva sin guardar, se guarda antes: el listado usa la del almacén.
      if (secret) await save(false);
      models = await invoke<ChatModelView[]>('chat_list_models', { config: config() });
      message = t('chat.modelsLoaded', { n: models.length });
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
  }

  async function save(announce = true) {
    apply(await invoke<ChatConfigView>('chat_set_config', { config: config(), secret: secret || null }));
    secret = '';
    if (announce) message = t('chat.saved');
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = message = '';
    try {
      await save();
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
  }
</script>

<section class="catalog chat-provider" aria-labelledby="chat-provider-heading" data-testid="chat-provider">
  <h2 id="chat-provider-heading">{t('chat.title')}</h2>
  <p class="lead">{t('chat.lead')}</p>
  <form onsubmit={submit}>
    <label>{t('chat.kind')}
      <select data-testid="chat-kind" bind:value={kind}>
        {#each kinds as option (option)}<option value={option}>{t(`chat.kind.${option}`)}</option>{/each}
      </select>
    </label>
    <label>{t('chat.url')}
      <input data-testid="chat-url" maxlength="2048" spellcheck="false" autocomplete="off" bind:value={baseUrl} />
    </label>
    <label>{t('chat.key')}
      <input data-testid="chat-key" type="password" autocomplete="off" spellcheck="false" bind:value={secret} />
    </label>
    <p class="note" data-testid="chat-key-state">{saved ? t('chat.keySaved') : t('chat.keyNone')}</p>
    <label>{t('chat.model')}
      {#if models.length}
        <select data-testid="chat-model" bind:value={model}>
          {#if !models.some((entry) => entry.id === model)}<option value={model}>{model || t('chat.pick')}</option>{/if}
          {#each models as entry (entry.id)}<option value={entry.id}>{entry.display_name ?? entry.id}</option>{/each}
        </select>
      {:else}
        <input data-testid="chat-model" maxlength="200" spellcheck="false" autocomplete="off" bind:value={model} />
      {/if}
    </label>
    <div class="actions">
      <button type="button" class="secondary" data-testid="chat-load-models" disabled={busy} onclick={loadModels}>{t('chat.models')}</button>
      <button class="primary" data-testid="chat-save" disabled={busy || !model.trim()}>{t('chat.save')}</button>
    </div>
  </form>
  {#if error || message}
    <p class={error ? 'host-error inline' : 'ok'} role={error ? 'alert' : 'status'} data-testid="chat-status">{error || message}</p>
  {/if}
</section>

<style>
  .chat-provider { display: grid; gap: 6px; }
  h2 { margin: 12px 0 2px; font-size: 1rem; }
  .lead, .note { margin: 0; color: var(--muted); font-size: .82rem; }
  form { display: grid; gap: 6px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input, select {
    width: 100%; color: var(--ink); background: var(--surface); border: 1px solid #3a5c66;
    border-radius: 8px; padding: 8px; font: inherit;
  }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
  .ok { margin: 0; color: var(--aqua); }
</style>
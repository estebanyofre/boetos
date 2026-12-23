<script lang="ts">
  import Btn from '../shared/Btn.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import type { ChatConfig, ChatConfigView, ChatModelView, ChatProviderKind, SavedKeyView } from '../shared/ipc.generated';
  import { lookup, t } from '../shared/i18n.svelte';
  import { confirmAction } from './confirm.svelte';
  import { errorCode } from './task-api';
  import ChatGptAccount from './ChatGptAccount.svelte';
  import { chatgpt } from './chatgpt.svelte';

  const kinds: ChatProviderKind[] = ['chat_gpt', 'open_ai', 'anthropic', 'gemini', 'ollama', 'compatible'];

  /** Espejo de ProviderKind::default_base_url del host; el host sigue siendo quien valida la URL. */
  const defaults: Record<ChatProviderKind, string> = {
    open_ai: 'https://api.openai.com/v1',
    anthropic: 'https://api.anthropic.com/v1',
    gemini: 'https://generativelanguage.googleapis.com/v1beta',
    ollama: 'http://127.0.0.1:11434',
    compatible: '',
    chat_gpt: '',
  };

  let kind = $state<ChatProviderKind>('open_ai');
  let baseUrl = $state(defaults.open_ai);
  let previousKind: ChatProviderKind = 'open_ai';
  let model = $state('');
  let secret = $state('');
  let savedKeys = $state<SavedKeyView[]>([]);
  let models = $state<ChatModelView[]>([]);
  let message = $state('');
  let error = $state('');
  let busy = $state(false);

  /** Esquema, host y puerto de la dirección escrita: lo que el host compara antes de enviar la clave. */
  const target = $derived.by(() => {
    try { return new URL(baseUrl.trim() || defaults[kind]).origin; } catch { return ''; }
  });
  const savedKey = $derived(savedKeys.find((key) => key.kind === kind));
  const keyState = $derived(
    !savedKey ? t('chat.keyNone')
      : !savedKey.destination ? t('chat.keyNowhere')
        : t(savedKey.destination === target ? 'chat.keySaved' : 'chat.keyElsewhere', { where: savedKey.destination }),
  );

  const config = (): ChatConfig => ({ kind, base_url: baseUrl, model });

  function fail(failure: unknown) {
    message = '';
    error = lookup(`error.${errorCode(failure) ?? 'unknown'}`, undefined, t('error.unknown'));
  }

  function apply(view: ChatConfigView) {
    savedKeys = view.saved_keys;
    chatgpt.selected = view.config?.kind === 'chat_gpt';
    if (view.config) {
      ({ kind, base_url: baseUrl, model } = view.config);
      previousKind = kind;
      // Una configuración guardada sin URL usa la de la familia: se muestra para poder editarla.
      if (!baseUrl) baseUrl = defaults[kind];
    }
  }

  /** Al cambiar de familia, la URL pasa a la de la nueva salvo que la persona ya la haya personalizado. */
  function changeKind() {
    if (!baseUrl.trim() || baseUrl === defaults[previousKind]) baseUrl = defaults[kind];
    previousKind = kind;
    models = [];
    // Una clave escrita para otra familia no viaja a la nueva.
    secret = '';
    error = message = '';
  }

  onMount(() => {
    void invoke<ChatConfigView>('chat_get_config').then((view) => {
      apply(view);
      // Con un proveedor ya guardado, la lista de modelos se pide sola.
      if (view.config && (view.credential_saved || view.config.kind === 'ollama')) void loadModels(true);
    }).catch(fail);
  });

  /** La sesión de ChatGPT cambió: con el plan disponible se piden sus modelos. */
  function accountChanged(ready: boolean) {
    models = [];
    if (ready && kind === 'chat_gpt') void loadModels(true);
  }

  /** Pide los modelos al proveedor. quiet (carga automática) no muestra error si falla. */
  async function loadModels(quiet = false) {
    if (busy) return;
    busy = true;
    error = message = '';
    try {
      // Si hay una clave nueva sin guardar, se guarda antes: el listado usa la del almacén.
      if (secret) await save(false);
      const asked = kind;
      const listed = await invoke<ChatModelView[]>('chat_list_models', { config: config() });
      if (asked !== kind) return;
      models = listed;
      // Con la cuenta de ChatGPT, el primero de la lista es el que la cuenta propone.
      if (kind === 'chat_gpt' && listed.length && !listed.some((entry) => entry.id === model)) model = listed[0].id;
      if (!quiet) message = t('chat.modelsLoaded', { n: models.length });
    } catch (failure) {
      if (!quiet) fail(failure);
    } finally {
      busy = false;
    }
  }

  async function save(announce = true) {
    apply(await invoke<ChatConfigView>('chat_set_config', { config: config(), secret: secret || null }));
    secret = '';
    if (announce) message = t('chat.saved');
  }

  async function forget() {
    if (busy || !(await confirmAction(t('chat.keyForgetAsk')))) return;
    busy = true;
    error = message = '';
    try {
      // Solo las claves: lo que la persona esté escribiendo en el formulario queda como está.
      savedKeys = (await invoke<ChatConfigView>('chat_forget_key', { kind })).saved_keys;
      message = t('chat.keyForgotten');
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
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
  <h2 id="chat-provider-heading" class="sr-only">{t('chat.title')}</h2>
  <p class="lead">{t('chat.lead')}</p>
  <form onsubmit={submit}>
    <label>{t('chat.kind')}
      <select data-testid="chat-kind" bind:value={kind} onchange={changeKind}>
        {#each kinds as option (option)}<option value={option}>{t(`chat.kind.${option}`)}</option>{/each}
      </select>
    </label>
    {#if kind === 'chat_gpt'}
      <ChatGptAccount onchange={accountChanged} />
    {:else}
    <label>{t('chat.url')}
      <input data-testid="chat-url" maxlength="2048" spellcheck="false" autocomplete="off" placeholder={t('chat.urlRequired')} bind:value={baseUrl} />
    </label>
    {#if baseUrl !== defaults[kind]}
      <Btn icon="refresh" label={t('chat.urlReset')} type="button" data-testid="chat-url-reset" onclick={() => baseUrl = defaults[kind]} />
    {/if}
    <label>{t('chat.key')}
      <input data-testid="chat-key" type="password" autocomplete="off" spellcheck="false" bind:value={secret} />
    </label>
    <p class="note" data-testid="chat-key-state">{keyState}</p>
    {#if savedKey}
      <div><Btn icon="trash" label={t('chat.keyForget')} variant="danger" type="button" data-testid="chat-key-forget" disabled={busy} onclick={forget} /></div>
    {/if}
    {/if}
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
      <Btn icon="refresh" label={t('chat.models')} variant="outline" type="button" data-testid="chat-load-models" disabled={busy} onclick={() => loadModels()} />
      <Btn icon="save" label={t('chat.save')} variant="solid" data-testid="chat-save" disabled={busy || !model.trim()} />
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
    width: 100%; color: var(--ink); background: var(--surface); border: 1px solid var(--outline);
    border-radius: 8px; padding: 8px; font: inherit;
  }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
  .ok { margin: 0; color: var(--aqua); }
</style>
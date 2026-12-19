<script lang="ts">
  import Profiles from './Profiles.svelte';
  import ChatProvider from './ChatProvider.svelte';
  import { native } from '../shared/visual-host';
  import { tick } from 'svelte';
  let profiles = $state(false);
  let launcher = $state<HTMLButtonElement>();

  /** Vuelve a los ajustes aún sin guardar y recupera el foco de teclado. */
  async function closeProfiles() {
    profiles = false;
    await tick();
    launcher?.focus();
  }
  import type { AppSettings, AppSettingsView } from '../shared/ipc.generated';
  import { lookup, setLanguage, t } from '../shared/i18n.svelte';
  import { errorCode } from './task-api';
  import type { ReviewApi } from './review-api';

  let { review, view, onchange }: {
    review: ReviewApi;
    view: AppSettingsView | undefined;
    onchange: (view: AppSettingsView) => void;
  } = $props();

  const defaults: AppSettings = {
    provider_id: '', endpoint: '', model: '', context_window: 32000,
    output_mode: 'json_schema', max_completion_tokens: 2000, language: 'es',
  };
  // Copia de trabajo: el formulario no toca los ajustes vigentes hasta guardar.
  // svelte-ignore state_referenced_locally
  let form = $state<AppSettings>({ ...defaults, ...(view?.settings ?? {}) });
  let secret = $state('');
  let message = $state('');
  let error = $state('');
  let busy = $state(false);

  let reference = $derived(view?.credential_reference ?? null);
  let saved = $derived(view?.credential_saved ?? false);
  /** Catálogo local de modelos que superaron la evaluación con proveedor real. */
  let catalog = $derived(view?.evaluated_models ?? []);

  /** Copia un modelo evaluado al formulario; recién se guarda al enviarlo. */
  function useCatalogEntry(entry: (typeof catalog)[number]) {
    form = {
      ...form, provider_id: entry.provider_id, model: entry.model,
      context_window: entry.context_window, output_mode: entry.output_mode,
      max_completion_tokens: entry.max_completion_tokens,
    };
  }

  function fail(failure: unknown) {
    message = '';
    error = lookup(`error.${errorCode(failure) ?? 'unknown'}`, undefined, t('error.unknown'));
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    message = '';
    try {
      const next = await review.setSettings({
        ...form,
        context_window: Number(form.context_window),
        max_completion_tokens: Number(form.max_completion_tokens),
      });
      if (next.settings) setLanguage(next.settings.language);
      onchange(next);
      message = t('settings.saved');
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
  }

  async function saveKey(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !reference || !secret) return;
    // La clave sale del campo antes de la llamada: nunca queda en el DOM ni en el estado.
    const value = secret;
    secret = '';
    busy = true;
    error = '';
    message = '';
    try {
      await review.saveCredential(reference, value);
      const status = await review.credentialStatus(reference);
      if (view) onchange({ ...view, credential_saved: status.saved });
      message = t('settings.cred.done');
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
  }

  async function removeKey() {
    if (busy || !reference) return;
    busy = true;
    error = '';
    message = '';
    try {
      await review.deleteCredential(reference);
      const status = await review.credentialStatus(reference);
      if (view) onchange({ ...view, credential_saved: status.saved });
      message = t('settings.cred.removed');
    } catch (failure) {
      fail(failure);
    } finally {
      busy = false;
    }
  }
</script>

{#if profiles}
  <Profiles back={closeProfiles} />
{:else}
<section class="settings" aria-labelledby="settings-heading">
  <header>
    <h1 id="settings-heading" tabindex="-1">{t('settings.title')}</h1>
    {#if native}
      <button class="secondary" data-testid="profiles-open" bind:this={launcher} onclick={() => profiles = true}>{t('profiles.title')} ›</button>
    {/if}
  </header>
  <p class="lead">{t('settings.lead')}</p>

  {#if native}<ChatProvider />{/if}

  <div class="disclosure">
    <h2>{t('settings.sent.title')}</h2>
    <p>{t('settings.sent.body')}</p>
    {#if view?.settings}
      <p class="where"><strong>{view.settings.provider_id}</strong> · {view.settings.endpoint}</p>
    {/if}
  </div>

  {#if error || message}
    <p class={error ? 'host-error inline' : 'ok'} role={error ? 'alert' : 'status'} data-testid="panel:settings-status">{error || message}</p>
  {/if}

  <section class="catalog" aria-labelledby="catalog-heading">
    <h2 id="catalog-heading">{t('settings.catalog.title')}</h2>
    {#if view?.settings}
      <p class="state" data-saved={view.model_evaluated}>
        {view.model_evaluated ? t('settings.catalog.evaluated') : t('settings.catalog.notEvaluated')}
      </p>
    {/if}
    {#if catalog.length}
      <ul class="catalog-list">
        {#each catalog as entry (entry.provider_id + '/' + entry.model)}
          <li>
            <button type="button" class="secondary" data-testid="panel:catalog-use"
              onclick={() => useCatalogEntry(entry)}>
              {entry.model}
              <span class="help">{t('settings.catalog.meta', { provider: entry.provider_id, context: entry.context_window })}</span>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="help">{t('settings.catalog.empty')}</p>
    {/if}
  </section>

  <form onsubmit={save}>
    <h2>{t('settings.provider')}</h2>
    <label for="provider-id">{t('settings.providerId')}</label>
    <input id="provider-id" data-testid="panel:settings-provider-id" bind:value={form.provider_id} autocomplete="off" spellcheck="false" required/>
    <p class="help">{t('settings.providerIdHelp')}</p>

    <label for="endpoint">{t('settings.endpoint')}</label>
    <input id="endpoint" data-testid="panel:settings-endpoint" type="url" bind:value={form.endpoint} autocomplete="off" spellcheck="false" required/>
    <p class="help">{t('settings.endpointHelp')}</p>

    <label for="model">{t('settings.model')}</label>
    <input id="model" data-testid="panel:settings-model" bind:value={form.model} autocomplete="off" spellcheck="false" required/>

    <label for="context">{t('settings.context')}</label>
    <input id="context" data-testid="panel:settings-context-window" type="number" min="1" step="1" bind:value={form.context_window} required/>

    <label for="output-mode">{t('settings.output')}</label>
    <select id="output-mode" data-testid="panel:settings-output-mode" bind:value={form.output_mode}>
      <option value="json_schema">{t('settings.output.json_schema')}</option>
      <option value="json_text">{t('settings.output.json_text')}</option>
    </select>

    <label for="max-tokens">{t('settings.maxTokens')}</label>
    <input id="max-tokens" data-testid="panel:settings-max-tokens" type="number" min="1" step="1" bind:value={form.max_completion_tokens} required/>

    <label for="language">{t('settings.language')}</label>
    <select id="language" data-testid="panel:settings-language" bind:value={form.language}>
      <option value="es">Español</option>
      <option value="en">English</option>
    </select>

    <div class="actions"><button type="submit" data-testid="panel:settings-save" class="primary" disabled={busy}>{t('settings.save')}</button></div>
  </form>

  <form class="credential" onsubmit={saveKey}>
    <h2>{t('settings.cred.title')}</h2>
    <p class="state" data-saved={saved}>{reference ? (saved ? t('settings.cred.saved') : t('settings.cred.none')) : t('settings.cred.needSettings')}</p>
    <label for="secret">{t('settings.cred.field')}</label>
    <input id="secret" data-testid="panel:credential-input" type="password" bind:value={secret} autocomplete="off" spellcheck="false" disabled={!reference}/>
    <p class="help">{t('settings.cred.where')}</p>
    <div class="actions">
      <button type="submit" data-testid="panel:credential-save" class="primary" disabled={busy || !reference || !secret}>{t('settings.cred.save')}</button>
      <button type="button" class="secondary" disabled={busy || !reference || !saved} onclick={removeKey}>{t('settings.cred.delete')}</button>
    </div>
  </form>
</section>
{/if}

<style>
  header { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px; }
  .settings { padding: 21px 24px; display: grid; gap: 10px; max-width: 640px; }
  h1 { margin: 0; font-size: 1.4rem; letter-spacing: -.02em; }
  h2 { margin: 12px 0 2px; font-size: 1rem; }
  .lead, .help { margin: 0; color: var(--muted); font-size: .82rem; }
  /* Plano sobre la superficie de la ventana, como el resto de la vista: sin tarjeta encajada. */
  .disclosure {
    border: 0; border-inline-start: 3px solid var(--aqua); border-radius: 6px;
    padding: 6px 12px; background: rgba(120, 200, 190, 0.08);
  }
  .disclosure h2 { margin: 2px 0 0; font-size: .92rem; }
  .disclosure p { margin: 4px 0 0; font-size: .84rem; }
  .where { overflow-wrap: anywhere; color: var(--aqua); }
  form { display: grid; gap: 6px; }
  .credential { margin-top: 10px; border-top: 1px solid var(--line); padding-top: 4px; }
  input, select {
    width: 100%; color: var(--ink); background: var(--surface); border: 1px solid #3a5c66;
    border-radius: 8px; padding: 8px; font: inherit;
  }
  input:disabled { opacity: .5; }
  .actions { display: flex; gap: 8px; margin-top: 6px; }
  .ok { margin: 0; color: var(--aqua); }
  .state { margin: 0; font-size: .86rem; }
  .state[data-saved='false'] { color: #ffdc91; }
  .catalog-list { list-style: none; margin: 8px 0 0; padding: 0; display: grid; gap: 6px; }
  .catalog-list button { width: 100%; text-align: left; display: grid; gap: 2px; }
</style>

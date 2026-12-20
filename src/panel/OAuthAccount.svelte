<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { OAuthInput, OAuthView } from '../shared/ipc.generated';
  import { errorCode } from './task-api';

  /**
   * Cuenta de la plataforma (OAuth con PKCE): se carga la app registrada, se inicia sesión en el
   * navegador y, mientras haya sesión, el chat usa ese token en lugar de la clave. Los tokens y
   * el secreto del cliente nunca vuelven a esta pantalla.
   */
  let { onchange = () => {} }: { onchange?: () => void } = $props();

  /** Datos de plataformas conocidas; los permisos pueden editarse antes de guardar. */
  const presets = {
    google: {
      auth_url: 'https://accounts.google.com/o/oauth2/v2/auth',
      token_url: 'https://oauth2.googleapis.com/token',
      scopes: 'https://www.googleapis.com/auth/generative-language.retriever',
    },
  } as const;

  let view = $state<OAuthView>();
  let clientId = $state('');
  let clientSecret = $state('');
  let authUrl = $state('');
  let tokenUrl = $state('');
  let scopes = $state('');
  let waiting = $state(false);
  let busy = $state(false);
  let error = $state('');
  let message = $state('');

  function fail(failure: unknown) {
    message = '';
    error = lookup(`error.${errorCode(failure) ?? 'unknown'}`, undefined, t('error.unknown'));
  }

  function apply(next: OAuthView) {
    view = next;
    if (next.configured) {
      clientId = next.client_id;
      authUrl = next.auth_url;
      tokenUrl = next.token_url;
      scopes = next.scopes.join(' ');
    }
  }

  onMount(() => { void invoke<OAuthView>('oauth_get').then(apply).catch(fail); });

  const input = (): OAuthInput => ({
    client_id: clientId, client_secret: clientSecret || null, auth_url: authUrl, token_url: tokenUrl,
    scopes: scopes.split(/\s+/).filter(Boolean),
  });

  function preset(name: keyof typeof presets) {
    ({ auth_url: authUrl, token_url: tokenUrl, scopes } = presets[name]);
  }

  async function save() {
    busy = true; error = message = '';
    try {
      apply(await invoke<OAuthView>('oauth_save', { input: input() }));
      clientSecret = '';
      message = t('oauth.saved');
    } catch (failure) { fail(failure); } finally { busy = false; }
  }

  async function login() {
    busy = waiting = true; error = message = '';
    try {
      apply(await invoke<OAuthView>('oauth_login'));
      message = t('oauth.connected');
      onchange();
    } catch (failure) { fail(failure); } finally { busy = waiting = false; }
  }

  async function logout() {
    busy = true; error = message = '';
    try {
      apply(await invoke<OAuthView>('oauth_logout'));
      onchange();
    } catch (failure) { fail(failure); } finally { busy = false; }
  }
</script>

<details class="oauth" data-testid="oauth">
  <summary>{t('oauth.title')}{view?.connected ? ` · ${t('oauth.on')}` : ''}</summary>
  <p class="note">{t('oauth.lead')}</p>
  <div class="presets">
    <Btn icon="link" label={t('oauth.presetGoogle')} variant="outline" type="button" data-testid="oauth-preset-google" onclick={() => preset('google')} />
  </div>
  <label>{t('oauth.clientId')}<input data-testid="oauth-client-id" maxlength="256" spellcheck="false" autocomplete="off" bind:value={clientId} /></label>
  <label>{t('oauth.clientSecret')}<input data-testid="oauth-client-secret" type="password" spellcheck="false" autocomplete="off" bind:value={clientSecret} /></label>
  {#if view?.has_client_secret}<p class="note">{t('oauth.secretSaved')}</p>{/if}
  <label>{t('oauth.authUrl')}<input data-testid="oauth-auth-url" maxlength="2048" spellcheck="false" autocomplete="off" bind:value={authUrl} /></label>
  <label>{t('oauth.tokenUrl')}<input data-testid="oauth-token-url" maxlength="2048" spellcheck="false" autocomplete="off" bind:value={tokenUrl} /></label>
  <label>{t('oauth.scopes')}<input data-testid="oauth-scopes" spellcheck="false" autocomplete="off" bind:value={scopes} /></label>
  <div class="actions">
    <Btn icon="save" label={t('oauth.save')} variant="outline" type="button" data-testid="oauth-save" disabled={busy} onclick={save} />
    {#if view?.connected}
      <Btn icon="power" label={t('oauth.logout')} variant="outline" type="button" data-testid="oauth-logout" disabled={busy} onclick={logout} />
    {:else if waiting}
      <Btn icon="close" label={t('oauth.cancel')} variant="outline" type="button" data-testid="oauth-cancel" onclick={() => void invoke('oauth_cancel')} />
    {:else}
      <Btn icon="share" label={t('oauth.login')} variant="solid" type="button" data-testid="oauth-login" disabled={busy || !view?.configured} onclick={login} />
    {/if}
  </div>
  {#if waiting}<p class="note" role="status" data-testid="oauth-waiting">{t('oauth.waiting')}</p>{/if}
  {#if error || message}
    <p class={error ? 'host-error inline' : 'ok'} role={error ? 'alert' : 'status'} data-testid="oauth-status">{error || message}</p>
  {/if}
</details>

<style>
  .oauth { margin-top: 14px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; display: grid; gap: 8px; }
  summary { cursor: pointer; color: var(--aqua); }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input { width: 100%; padding: 8px; font: inherit; font-size: .92rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .note { margin: 0; color: var(--muted); font-size: .8rem; }
  .actions, .presets { display: flex; gap: 8px; flex-wrap: wrap; }
</style>

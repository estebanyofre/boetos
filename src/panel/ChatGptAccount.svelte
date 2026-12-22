<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onDestroy, onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { ChatGptView } from '../shared/ipc.generated';
  import { chatgpt, openUsage } from './chatgpt.svelte';
  import { errorCode } from './task-api';

  /**
   * Cuenta de ChatGPT: iniciar sesión en el navegador, ver con qué cuenta se usa el plan y
   * cerrarla. Los tokens nunca llegan a esta pantalla. `onchange` avisa que la sesión cambió,
   * para volver a pedir los modelos.
   */
  let { onchange }: { onchange: (ready: boolean) => void } = $props();

  let waiting = $state(false);
  let busy = $state(false);
  let error = $state('');
  let message = $state('');
  let welcome = $state<HTMLDialogElement>();

  const view = $derived(chatgpt.view);
  const ready = $derived(!!view?.connected && view.plan_enabled);

  function fail(failure: unknown) {
    message = '';
    error = lookup(`error.${errorCode(failure) ?? 'unknown'}`, undefined, t('error.unknown'));
  }

  function apply(next: ChatGptView) {
    chatgpt.view = next;
    onchange(next.connected && next.plan_enabled);
  }

  onMount(() => { void invoke<ChatGptView>('chatgpt_get').then(apply).catch(fail); });

  // La espera pertenece a esta tarjeta: al salir de ella se abandona.
  onDestroy(() => { if (waiting) void invoke('chatgpt_cancel'); });

  $effect(() => {
    if (view?.show_welcome && welcome && !welcome.open) welcome.showModal();
    else if (!view?.show_welcome && welcome?.open) welcome.close();
  });

  async function login(another: boolean) {
    busy = waiting = true; error = message = '';
    try {
      apply(await invoke<ChatGptView>('chatgpt_login', { another }));
    } catch (failure) { fail(failure); } finally { busy = waiting = false; }
  }

  async function logout() {
    busy = true; error = message = '';
    try {
      const next = await invoke<ChatGptView>('chatgpt_logout');
      apply(next);
      message = next.revocation_unconfirmed ? t('chatgpt.revokeUnconfirmed') : t('chatgpt.signedOut');
    } catch (failure) { fail(failure); } finally { busy = false; }
  }

  function acknowledge() {
    void invoke<ChatGptView>('chatgpt_ack').then((next) => { chatgpt.view = next; }).catch(fail);
  }
</script>

<div class="account" data-testid="chatgpt">
  {#if view?.connected}
    <p data-testid="chatgpt-account">{view.email ? t('chatgpt.signedAs', { email: view.email }) : t('chatgpt.signed')}</p>
    {#if ready}
      <p class="ok">{t('chatgpt.usingPlan')}</p>
    {:else}
      <p class="host-error inline" role="alert" data-testid="chatgpt-no-plan">{t('error.chatgpt_plan_disabled')}</p>
    {/if}
  {:else}
    <p class="note">{t('chatgpt.lead')}</p>
  {/if}
  <div class="actions">
    {#if waiting}
      <Btn icon="close" label={t('chatgpt.cancel')} variant="outline" type="button" data-testid="chatgpt-cancel" onclick={() => void invoke('chatgpt_cancel')} />
    {:else}
      {#if !ready}
        <Btn icon="share" label={t('chatgpt.continue')} variant="solid" type="button" data-testid="chatgpt-login" disabled={busy} onclick={() => login(false)} />
      {/if}
      {#if view?.registered && !view.connected}
        <Btn icon="users" label={t('chatgpt.another')} variant="outline" type="button" data-testid="chatgpt-another" disabled={busy} onclick={() => login(true)} />
      {/if}
      {#if view?.connected}
        <Btn icon="power" label={t('chatgpt.logout')} variant="outline" type="button" data-testid="chatgpt-logout" disabled={busy} onclick={logout} />
      {/if}
    {/if}
    <Btn icon="link" label={t('chatgpt.usage')} variant="outline" type="button" data-testid="chatgpt-usage" onclick={openUsage} />
  </div>
  {#if waiting}<p class="note" role="status" data-testid="chatgpt-waiting">{t('chatgpt.waiting')}</p>{/if}
  {#if error || message}
    <p class={error ? 'host-error inline' : 'ok'} role={error ? 'alert' : 'status'} data-testid="chatgpt-status">{error || message}</p>
  {/if}
</div>

<dialog bind:this={welcome} aria-labelledby="chatgpt-welcome" data-testid="chatgpt-welcome" oncancel={(event) => { event.preventDefault(); acknowledge(); }}>
  <h1 id="chatgpt-welcome">{t('chatgpt.welcomeTitle')}</h1>
  <p>{t('chatgpt.welcome')}</p>
  <div class="actions end">
    <Btn icon="check" label={t('chatgpt.gotIt')} variant="solid" type="button" data-testid="chatgpt-welcome-ok" onclick={acknowledge} />
  </div>
</dialog>

<style>
  .account { display: grid; gap: 8px; }
  p { margin: 0; overflow-wrap: anywhere; }
  .note { color: var(--muted); font-size: .82rem; }
  .ok { color: var(--aqua); font-size: .86rem; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .end { justify-content: flex-end; margin-top: 18px; }
  dialog { width: min(440px, 92vw); padding: 20px; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 12px; }
  dialog::backdrop { background: #061017cf; }
  h1 { margin: 0 0 12px; font-size: 1.2rem; }
</style>

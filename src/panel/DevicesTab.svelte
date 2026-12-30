<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import Btn from '../shared/Btn.svelte';
  import { locale, lookup, t } from '../shared/i18n.svelte';
  import { REMOTE_CHANGED_EVENT, type RemoteAction, type RemoteView } from '../shared/ipc.generated';
  import { confirmAction } from './confirm.svelte';

  let view = $state<RemoteView>();
  let error = $state('');
  let busy = $state(false);
  let secondsLeft = $state(0);

  async function manage(request: RemoteAction) {
    error = '';
    try {
      view = await invoke<RemoteView>('remote_manage', { request });
      secondsLeft = view.pairing.state === 'offered' ? view.pairing.seconds_left : 0;
    } catch (failure) {
      error = lookup(`devices.error.${failure}`, {}, t('profiles.error'));
    }
  }

  /** Una acción de la persona a la vez; los avisos del host siguen actualizando la vista. */
  async function act(request: RemoteAction) {
    if (busy) return;
    busy = true;
    await manage(request);
    busy = false;
  }

  /** Contesta sobre el código en pantalla; el host rechaza uno que ya no espera. */
  function answer(accept: boolean) {
    if (view?.pairing.state === 'confirm') void act({ action: 'confirm', code: view.pairing.code, accept });
  }

  onMount(() => {
    let stop: (() => void) | undefined;
    let closed = false;
    void listen(REMOTE_CHANGED_EVENT, () => void manage({ action: 'get' })).then((unlisten) => {
      if (closed) unlisten();
      else stop = unlisten;
    });
    void manage({ action: 'get' });
    const timer = setInterval(() => {
      if (secondsLeft > 0 && --secondsLeft === 0) void manage({ action: 'get' });
    }, 1000);
    return () => {
      closed = true;
      stop?.();
      clearInterval(timer);
    };
  });

  const added = (seconds: number) => new Date(seconds * 1000).toLocaleDateString(locale.lang);
</script>

<section class="devices" aria-label={t('tab.devices')}>
  <p class="help">{t('devices.lead')}</p>
  <p class="help" data-testid="devices-no-app">{t('devices.noApp')}</p>
  {#if view}
    <label class="check-label" for="remote-enabled">
      <input id="remote-enabled" type="checkbox" data-testid="remote-enabled" checked={view.enabled} disabled={busy}
        onchange={async (event) => {
          const box = event.currentTarget;
          await act({ action: 'enable', enabled: box.checked });
          box.checked = view?.enabled ?? false;
        }} />
      {t('devices.enable')}
    </label>
    {#if view.enabled && !view.running}<p role="status">{t('devices.notRunning')}</p>{/if}

    {#if view.running}
      {#if view.pairing.state === 'offered'}
        <div class="pairing">
          <img data-testid="remote-qr" alt={t('devices.qr')} width="240" height="240"
            src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(view.pairing.qr_svg)}`} />
          <p class="help">{t('devices.scan', { seconds: secondsLeft })}</p>
          <Btn icon="close" label={t('profiles.cancel')} variant="outline" disabled={busy} data-testid="remote-pair-cancel"
            onclick={() => act({ action: 'cancel_pairing' })} />
        </div>
      {:else if view.pairing.state === 'confirm'}
        <div class="pairing" role="group" aria-label={t('devices.confirm')}>
          <p>{t('devices.wants', { name: view.pairing.name })}</p>
          <p class="code" data-testid="remote-code">{view.pairing.code}</p>
          <p class="help">{t('devices.sameCode')}</p>
          <div class="row">
            <Btn icon="check" label={t('devices.accept')} variant="solid" disabled={busy} data-testid="remote-accept"
              onclick={() => answer(true)} />
            <Btn icon="close" label={t('devices.reject')} variant="danger" disabled={busy} data-testid="remote-reject"
              onclick={() => answer(false)} />
          </div>
        </div>
      {:else}
        <div class="row">
          <Btn icon="plus" label={t('devices.pair')} variant="solid" disabled={busy} data-testid="remote-pair"
            onclick={() => act({ action: 'pair' })} />
        </div>
      {/if}
    {/if}

    {#if view.devices.length}
      <ul class="list" data-testid="remote-devices">
        {#each view.devices as device (device.id)}
          <li>
            <span><strong>{device.name || t('devices.unnamed')}</strong> · {added(device.added_at)}</span>
            <Btn icon="trash" label={t('devices.forget')} variant="danger" disabled={busy} data-testid="remote-forget"
              onclick={async () => {
                if (await confirmAction(t('devices.forgetAsk'))) await act({ action: 'forget', id: device.id });
              }} />
          </li>
        {/each}
      </ul>
    {:else}
      <p class="help" data-testid="remote-empty">{t('devices.empty')}</p>
    {/if}
    {#if view.levels.length}
      <p class="help">{t('devices.levels')}</p>
      <ul class="list" data-testid="remote-levels">
        {#each view.levels as entry (entry.chat)}
          <li>
            <span><strong>{entry.title || t('devices.untitled')}</strong> · {t(`approval.${entry.level}`)} · {entry.device || t('devices.unnamed')}</span>
            <Btn icon="shield" label={t('devices.resetLevel')} variant="outline" disabled={busy} data-testid="remote-reset-level"
              onclick={() => act({ action: 'reset_level', chat: entry.chat })} />
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
  {#if error}<p role="alert" data-testid="remote-error">{error}</p>{/if}
</section>

<style>
  .devices { display: grid; gap: 10px; max-width: 640px; }
  .help { margin: 0; color: var(--muted); font-size: .8rem; }
  .pairing { display: grid; gap: 8px; justify-items: start; }
  img { background: #fff; border-radius: 8px; padding: 8px; box-sizing: content-box; }
  .code { margin: 0; font: 600 2rem/1.2 Consolas, monospace; letter-spacing: .2em; }
  .row { display: flex; gap: 10px; flex-wrap: wrap; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { display: flex; justify-content: space-between; align-items: center; gap: 8px; border-top: 1px solid var(--line); padding-top: 8px; overflow-wrap: anywhere; }
</style>

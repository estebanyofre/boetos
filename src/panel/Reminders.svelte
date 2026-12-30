<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import Btn from '../shared/Btn.svelte';
  import { locale, t } from '../shared/i18n.svelte';
  import type { ReminderView } from '../shared/ipc.generated';
  import { confirmAction } from './confirm.svelte';

  let items = $state<ReminderView[]>([]);
  let failed = $state(false);

  const when = (seconds: number) =>
    new Date(seconds * 1000).toLocaleString(locale.lang, { dateStyle: 'medium', timeStyle: 'short' });

  async function load() {
    try {
      items = await invoke<ReminderView[]>('reminder_list');
      failed = false;
    } catch {
      failed = true;
    }
  }

  onMount(() => {
    // El host avisa al crear, sonar, perderse o quitarse uno.
    const stop = listen('orchestra_changed', () => void load());
    void stop.then(load);
    return () => void stop.then((off) => off());
  });

  /** Cancelar un pendiente pide confirmación; un perdido se descarta directo. */
  async function remove(item: ReminderView) {
    if (!item.lost && !(await confirmAction(t('reminders.cancelAsk', { text: item.text })))) return;
    try {
      await invoke('reminder_remove', { id: item.id });
    } catch (code) {
      // Si ya no está, alcanza con releer.
      if (code !== 'not_found') {
        failed = true;
        return;
      }
    }
    await load();
  }
</script>

<h2 id="reminders-title">{t('reminders.title')} <small>{items.length}</small></h2>
{#if failed}<p role="alert">{t('reminders.error')}</p>{/if}
{#if items.length}
  <ul aria-labelledby="reminders-title" data-testid="reminders">
    {#each items as item (item.id)}
      <li class={{ lost: item.lost }}>
        <span class="when"><time datetime={new Date(item.at * 1000).toISOString()}>{when(item.at)}</time>
          {#if item.lost}<strong>{t('reminders.lost')}</strong>{/if}</span>
        <span class="text">{item.text}</span>
        <Btn icon={item.lost ? 'close' : 'trash'} variant="outline" data-testid="reminder-remove"
          label={t(item.lost ? 'reminders.discard' : 'reminders.cancel', { text: item.text })} onclick={() => remove(item)} />
      </li>
    {/each}
  </ul>
{:else}
  <p class="empty">{t('reminders.empty')}</p>
{/if}

<style>
  h2 { margin: 8px 0 0; font-size: .8rem; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); }
  h2 small { font-size: .78rem; opacity: .7; }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  li { display: grid; grid-template-columns: auto 1fr auto; gap: 4px 10px; align-items: center; background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 4px 6px 4px 10px; }
  .when { color: var(--muted); font-size: .76rem; display: grid; }
  .lost .when strong { color: #ffbbaa; font-weight: 600; }
  .text { font-size: .86rem; overflow-wrap: anywhere; min-width: 0; }
  .empty { margin: 0; color: var(--muted); font-size: .86rem; }
  [role=alert] { color: #ffbbaa; margin: 0; }
</style>

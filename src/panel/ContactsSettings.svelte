<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { locale, t, type MessageKey } from '../shared/i18n.svelte';
  import type { ContactAction, ContactMessageView, ContactsView, ContactView } from '../shared/ipc.generated';

  /** Personas vinculadas y todo lo conversado entre los dos Boetos. */
  let view = $state<ContactsView>();
  let error = $state('');
  let name = $state('');
  let invite = $state('');
  let to = $state('');
  let text = $state('');
  let options = $state('');
  /** El envío a la vista: nada sale sin mostrar antes el texto exacto. */
  let preview = $state<{ id: string; text: string; action: ContactAction }>();

  const ERRORS = ['invalid', 'offline', 'unlinked', 'too_many', 'stale'];

  async function run(request: ContactAction) {
    error = '';
    try {
      view = await invoke<ContactsView>('contacts_manage', { request });
      name ||= view.name;
      return true;
    } catch (code) {
      error = t(`contacts.error.${ERRORS.includes(String(code)) ? code : 'other'}` as MessageKey);
      return false;
    }
  }

  onMount(() => {
    void run({ action: 'get' });
    const stop = listen('contacts_changed', () => void run({ action: 'get' }));
    return () => void stop.then((done) => done());
  });

  const lines = (value: string) => value.split('\n').map((line) => line.trim()).filter(Boolean);

  function review(contact: ContactView) {
    const slots = lines(options);
    preview = {
      id: contact.id,
      text: [text.trim(), ...slots.map((slot) => `• ${slot}`)].join('\n'),
      action: { action: 'send', id: contact.id, text, options: slots },
    };
  }

  function answer(message: ContactMessageView, choice: number | null) {
    preview = {
      id: message.contact,
      text: choice === null ? t('contacts.none_works') : message.options[choice],
      action: { action: 'reply', id: message.contact, request: message.id, choice },
    };
  }

  async function confirmSend() {
    if (preview && await run(preview.action)) {
      preview = undefined;
      text = '';
      options = '';
    }
  }

  const answered = (message: ContactMessageView) =>
    view?.messages.find((other) => other.reply_to === message.id && other.contact === message.contact);
</script>

{#if view}
  <section aria-labelledby="contacts-settings">
    <h3 id="contacts-settings">{t('contacts.title')}</h3>
    <p>{t('contacts.help')}</p>

    {#if view.state === 'confirm' || view.state === 'waiting'}
      <div class="card" data-testid="contacts-code">
        <p>{view.peer ? t('contacts.compareWith', { name: view.peer }) : t('contacts.compare')}</p>
        <strong class="code">{view.code}</strong>
        {#if view.state === 'confirm'}
          <div class="actions">
            <button type="button" onclick={() => run({ action: 'confirm', code: view!.code, accept: true })}>{t('contacts.match')}</button>
            <button type="button" onclick={() => run({ action: 'confirm', code: view!.code, accept: false })}>{t('contacts.mismatch')}</button>
          </div>
        {:else}
          <p>{t('contacts.waiting')}</p>
        {/if}
      </div>
    {:else}
      <label class="field">{t('contacts.myName')}
        <input data-testid="contacts-name" bind:value={name} maxlength="60" autocomplete="off" />
      </label>
      <div class="actions">
        <button type="button" data-testid="contacts-invite" disabled={!name.trim()} onclick={() => run({ action: 'invite', name })}>{t('contacts.invite')}</button>
      </div>
      {#if view.state === 'invited'}
        <label class="field">{t('contacts.invitation')}
          <textarea data-testid="contacts-invitation" readonly rows="3" value={view.invite}></textarea>
        </label>
        <button type="button" onclick={() => run({ action: 'cancel' })}>{t('contacts.cancel')}</button>
      {/if}
      <label class="field">{t('contacts.paste')}
        <input data-testid="contacts-paste" bind:value={invite} autocomplete="off" spellcheck="false" />
      </label>
      <button type="button" disabled={!name.trim() || !invite.trim()}
        onclick={async () => { if (await run({ action: 'join', name, invite })) invite = ''; }}>{t('contacts.join')}</button>
      {#if view.state === 'failed'}<p role="alert">{t('contacts.failed')}</p>{/if}
    {/if}

    {#each view.contacts as contact (contact.id)}
      <article data-testid="contacts-person">
        <strong>{contact.name}</strong>
        {#if contact.linked}
          <label><input type="checkbox" data-testid="contacts-messages" checked={contact.can_message}
            onchange={(event) => run({ action: 'permit', id: contact.id, messages: event.currentTarget.checked, schedule: contact.can_schedule })} />
            {t('contacts.canMessage')}</label>
          <label><input type="checkbox" checked={contact.can_schedule}
            onchange={(event) => run({ action: 'permit', id: contact.id, messages: contact.can_message, schedule: event.currentTarget.checked })} />
            {t('contacts.canSchedule')}</label>
        {:else}
          <p>{t('contacts.unlinked')}</p>
        {/if}
        <details open={to === contact.id}
          ontoggle={(event) => { if (event.currentTarget.open) to = contact.id; else if (to === contact.id) to = ''; }}>
          <summary>{t('contacts.conversation')}</summary>
          <ul>
            {#each view.messages.filter((message) => message.contact === contact.id) as message (`${message.outgoing}${message.id}`)}
              <li data-testid="contacts-message">
                <small>{message.outgoing ? t('contacts.me') : contact.name} · {new Date(message.at * 1000).toLocaleString(locale.lang)} ·
                  {t(`contacts.delivery.${message.delivery}` as MessageKey)}</small>
                <p>{message.reply_to && message.choice === null ? t('contacts.none_works') : message.text}</p>
                {#if message.options.length}
                  {@const done = answered(message)}
                  <ul>
                    {#each message.options as option, index (index)}
                      <li>
                        {done?.choice === index ? '✔ ' : ''}{option}
                        {#if !message.outgoing && !done && message.delivery === 'received' && contact.linked}
                          <button type="button" onclick={() => answer(message, index)}>{t('contacts.choose')}</button>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                  {#if !message.outgoing && !done && message.delivery === 'received' && contact.linked}
                    <button type="button" onclick={() => answer(message, null)}>{t('contacts.none_works')}</button>
                  {/if}
                {/if}
              </li>
            {/each}
          </ul>
          {#if contact.linked}
            <label class="field">{t('contacts.text')}
              <textarea data-testid="contacts-text" bind:value={text} rows="2" maxlength="2000"></textarea>
            </label>
            <label class="field">{t('contacts.options')}
              <textarea data-testid="contacts-options" bind:value={options} rows="2"></textarea>
            </label>
            <button type="button" data-testid="contacts-review" disabled={!text.trim()} onclick={() => review(contact)}>{t('contacts.review')}</button>
          {/if}
        </details>
        {#if preview?.id === contact.id}
          <div class="card" data-testid="contacts-preview">
            <p>{t('contacts.willSend', { name: contact.name })}</p>
            <pre>{preview.text}</pre>
            <div class="actions">
              <button type="button" data-testid="contacts-send" onclick={confirmSend}>{t('contacts.send')}</button>
              <button type="button" onclick={() => { preview = undefined; }}>{t('contacts.cancel')}</button>
            </div>
          </div>
        {/if}
        <div class="actions">
          {#if contact.linked}
            <button type="button" onclick={() => run({ action: 'remove', id: contact.id, forget: false })}>{t('contacts.cut')}</button>
          {/if}
          <button type="button" onclick={() => run({ action: 'remove', id: contact.id, forget: true })}>{t('contacts.forget')}</button>
        </div>
      </article>
    {/each}
    {#if error}<p role="alert">{error}</p>{/if}
  </section>
{/if}

<style>
  section { display: grid; gap: .5rem; justify-items: start; }
  h3, p { margin: 0; }
  article, .card { display: grid; gap: .35rem; justify-items: start; width: 100%; padding: .5rem; border: 1px solid var(--line); border-radius: .5rem; overflow-wrap: anywhere; }
  .code { font-size: 1.4rem; letter-spacing: .2em; }
  .actions { display: flex; gap: .5rem; flex-wrap: wrap; }
  details { width: 100%; }
  .field { display: grid; gap: .25rem; width: 100%; }
  input:not([type]), textarea { padding: .4rem; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: .4rem; }
  ul { margin: .25rem 0; padding-inline-start: 1.1rem; }
  pre { margin: 0; white-space: pre-wrap; font: inherit; }
</style>

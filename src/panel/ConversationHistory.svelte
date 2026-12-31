<script lang="ts">
  import { onMount, tick } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { Conversation, ConversationMatch } from '../shared/ipc.generated';
  import { confirmAction } from './confirm.svelte';
  import type { ConversationSync } from './conversations.svelte';
  import { errorCode } from './task-api';

  let { conversations, onopen }: {
    conversations: ConversationSync;
    onopen: (id: string, messageId?: string) => void;
  } = $props();

  const SIZE = 25;
  let input: HTMLInputElement;
  let list: HTMLElement;
  let dialog: HTMLDialogElement;
  let titleInput: HTMLInputElement;
  let query = $state('');
  let searched = $state('');
  let page = $state(0);
  let results = $state<ConversationMatch[]>([]);
  let searching = $state(false);
  let searchFailed = $state(false);
  let request = 0;
  let failure = $state('');
  let exported = $state(false);
  let exporting = $state(false);
  let renameId = '';
  let title = $state('');
  let renameFailure = $state('');
  let renaming = $state(false);
  const description = (code: string) => lookup(`error.${code}`, undefined, t('error.unknown'));
  const historyPage = $derived(Math.min(page, Math.max(0, Math.ceil(conversations.items.length / SIZE) - 1)));
  const chats = $derived(conversations.items.slice(historyPage * SIZE, (historyPage + 1) * SIZE));
  const chatsById = $derived(new Map(conversations.items.map((chat) => [chat.id, chat])));
  const current = $derived(searched ? page : historyPage);
  const hasNext = $derived(searched ? results.length > SIZE : (current + 1) * SIZE < conversations.items.length);
  onMount(() => {
    input.focus();
    return () => { request++; };
  });

  /** Pide una página y descarta respuestas de búsquedas que ya se reemplazaron o cerraron. */
  async function changePage(next: number) {
    const token = ++request;
    page = next;
    failure = '';
    searchFailed = false;
    if (list) list.scrollTop = 0;
    if (!searched) return;
    searching = true;
    results = [];
    try {
      const found = await conversations.search(searched, page * SIZE, SIZE + 1);
      if (token !== request) return;
      if (!found.length && page > 0) {
        await changePage(page - 1);
      } else {
        results = found;
      }
    } catch (error) {
      if (token === request) {
        searchFailed = true;
        failure = errorCode(error) ?? 'storage';
      }
    } finally {
      if (token === request) searching = false;
    }
  }

  /** El formulario nativo maneja Enter y la composición IME. Vacío vuelve al historial. */
  function search(event: SubmitEvent) {
    event.preventDefault();
    searched = query.trim();
    searching = false;
    void changePage(0);
  }

  /** Abre el diálogo con el título actual seleccionado para editarlo. */
  async function beginRename(conversation: Conversation) {
    if (renaming) return;
    renameId = conversation.id;
    title = conversation.title;
    renameFailure = '';
    await tick();
    dialog.showModal();
    titleInput.focus();
    titleInput.select();
  }

  /** Valida y guarda el título, manteniendo abierto el diálogo si hay un error. */
  async function rename(event: SubmitEvent) {
    event.preventDefault();
    if (renaming) return;
    renaming = true;
    renameFailure = (await conversations.rename(renameId, title)) ?? '';
    renaming = false;
    if (renameFailure) {
      titleInput.focus();
      return;
    }
    dialog.close();
    if (searched) {
      input.focus();
      await changePage(page);
    }
  }

  /** Pide confirmación antes del borrado y devuelve el foco a un control estable. */
  async function remove(conversation: Conversation) {
    failure = '';
    if (!(await confirmAction(t('conv.deleteConfirm')))) return;
    failure = (await conversations.remove(conversation.id, false)) ?? '';
    if (failure) return;
    input.focus();
    if (searched) await changePage(page);
  }

  /** Cambia si el chat va primero y vuelve a ordenar los resultados visibles. */
  async function pin(conversation: Conversation) {
    failure = (await conversations.pin(conversation.id, !conversation.pinned)) ?? '';
    if (!failure && searched) {
      input.focus();
      await changePage(page);
    }
  }

  /** Lee y guarda un único chat a la vez; cancelar el selector no es un error. */
  async function exportChat(conversation: Conversation) {
    if (exporting) return;
    exporting = true;
    exported = false;
    failure = '';
    try {
      exported = await conversations.exportMarkdown(conversation);
    } catch (error) {
      failure = errorCode(error) ?? 'storage';
    } finally {
      exporting = false;
    }
  }
</script>

{#snippet actions(conversation: Conversation)}
  <button type="button" class="icon-btn" title={t('conv.rename')} aria-label={t('conv.renameChat', { title: conversation.title })}
    onclick={() => beginRename(conversation)}><Icon name="edit" size={16} /></button>
  <button type="button" class="icon-btn" title={t('conv.export')} aria-label={t('conv.exportChat', { title: conversation.title })}
    aria-disabled={exporting} onclick={() => exportChat(conversation)}><Icon name="save" size={16} /></button>
  <button type="button" class="icon-btn pin" title={conversation.pinned ? t('conv.unpin') : t('conv.pin')}
    aria-label={conversation.pinned ? t('conv.unpin') : t('conv.pin')} aria-pressed={conversation.pinned}
    data-testid="panel:conversation-pin" onclick={() => pin(conversation)}><Icon name="pin" size={16} /></button>
  <button type="button" class="icon-btn" title={t('conv.delete')} aria-label={t('conv.delete')}
    data-testid="panel:conversation-delete" onclick={() => remove(conversation)}><Icon name="trash" size={16} /></button>
{/snippet}

<section class="history-panel" id="history-panel" aria-label={t('panel.history')}>
  <search aria-label={t('conv.searchLabel')}>
    <form class="history-search" onsubmit={search}>
      <label class="sr-only" for="history-query">{t('conv.searchLabel')}</label>
      <input id="history-query" name="query" type="search" placeholder={t('conv.searchLabel')} maxlength="500"
        autocapitalize="none" spellcheck={false} enterkeyhint="search" bind:value={query} bind:this={input} />
      <Btn type="submit" icon="search" label={t('conv.search')} variant="outline" />
    </form>
  </search>
  <div class="history-results" bind:this={list}>
    {#if searched}
      <p role="status" class="empty">
        {#if searching}{t('conv.searching')}
        {:else if !searchFailed}
          {results.length ? t('conv.searchCount', { count: Math.min(SIZE, results.length), page: page + 1 }) : t('conv.searchEmpty')}
        {/if}
      </p>
      <ul class="conv-list" aria-label={t('conv.searchResults')} data-testid="panel:search-results">
        {#each results.slice(0, SIZE) as hit (hit.message_id ?? hit.conversation_id)}
          {const conversation = $derived(chatsById.get(hit.conversation_id))}
          <li>
            <button type="button" class="conv-open" onclick={() => onopen(hit.conversation_id, hit.message_id ?? undefined)}>
              <span class="history-title">{hit.title}</span>
              <small>{hit.ordinal === null ? t('conv.searchTitle') : t('conv.searchMessage', { ordinal: hit.ordinal })}</small>
            </button>
            {#if conversation}{@render actions(conversation)}{/if}
          </li>
        {/each}
      </ul>
    {:else if chats.length}
      <ul class="conv-list" data-testid="panel:conversation-list">
        {#each chats as conversation (conversation.id)}
          <li>
            <button type="button" class="conv-open" aria-current={conversation.id === conversations.selected ? 'true' : undefined}
              aria-label={t('conv.open', { title: conversation.title })} onclick={() => onopen(conversation.id)}>
              <span class="history-title">{conversation.title}</span>
              {#if conversations.isReplying(conversation.id)}<small data-testid="panel:conversation-replying">{t('conv.thinking')}</small>
              {:else if conversations.unread[conversation.id]}<small class="new" data-testid="panel:conversation-unread">{t('conv.unread')}</small>{/if}
            </button>
            {@render actions(conversation)}
          </li>
        {/each}
      </ul>
    {:else if conversations.ready}
      <p class="empty">{t('conv.empty')}</p>
    {/if}
  </div>
  {#if current || hasNext || searching}
    <nav class="history-pages" aria-label={t('conv.pages')}>
      <button type="button" class="icon-btn" title={t('conv.prevPage')} aria-label={t('conv.prevPage')}
        aria-disabled={!current || searching} onclick={() => { if (current && !searching) void changePage(current - 1); }}><Icon name="back" /></button>
      <span role="status">{t('conv.page', { page: current + 1 })}</span>
      <button type="button" class="icon-btn" title={t('conv.nextPage')} aria-label={t('conv.nextPage')}
        aria-disabled={!hasNext || searching} onclick={() => { if (hasNext && !searching) void changePage(current + 1); }}><Icon name="forward" /></button>
    </nav>
  {/if}
  <p class="history-feedback" role="status">{exported ? t('conv.exported') : ''}</p>
  {#if failure}<p class="host-error inline" role="alert">{description(failure)}</p>{/if}
</section>

<dialog class="rename-dialog" aria-labelledby="rename-title" bind:this={dialog}>
  <form onsubmit={rename}>
    <h2 id="rename-title">{t('conv.rename')}</h2>
    <label for="rename-input">{t('conv.name')}</label>
    <input id="rename-input" name="title" bind:value={title} bind:this={titleInput} aria-invalid={renameFailure === 'invalid_input'}
      aria-describedby={renameFailure ? 'rename-error' : undefined} oninput={() => { renameFailure = ''; }} />
    {#if renameFailure}
      <p id="rename-error" role="alert">{renameFailure === 'invalid_input' ? t('conv.invalidName') : description(renameFailure)}</p>
    {/if}
    <div class="rename-actions">
      <button type="button" class="secondary" onclick={() => dialog.close()}>{t('conv.cancelRename')}</button>
      <button type="submit" class="primary" disabled={renaming}>{t('conv.saveName')}</button>
    </div>
  </form>
</dialog>

<style>
  .history-search, .history-pages, .rename-actions { display: flex; align-items: center; gap: 6px; }
  .history-search input { flex: 1; min-width: 0; }
  .history-pages { justify-content: center; }
  .history-pages [aria-disabled='true'] { opacity: .45; cursor: default; }
  .history-results { min-height: 0; overflow-y: auto; }
  input { border: 1px solid var(--outline); border-radius: 6px; padding: 7px; color: var(--ink); background: var(--base); }
  .history-feedback { margin: 0; }
  .rename-dialog { max-width: calc(100% - 28px); border: 1px solid var(--outline); border-radius: 10px; background: var(--base); color: var(--ink); }
  .rename-dialog::backdrop { background: rgb(0 0 0 / 50%); }
  .rename-dialog form { display: grid; gap: 8px; }
  .rename-dialog h2, .rename-dialog p { margin: 0; }
  .rename-actions { justify-content: end; }
</style>

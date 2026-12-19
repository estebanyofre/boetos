<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Robot from '../shared/avatar/Robot.svelte';
  import { animationFor } from '../shared/avatar/catalog';
  import Markdown from '../shared/Markdown.svelte';
  import { eventMessage, lookup, setLanguage, t } from '../shared/i18n.svelte';
  import type { AppSettingsView } from '../shared/ipc.generated';
  import type { ErrorCode } from '../shared/task-ipc/ErrorCode';
  import type { FeedbackRating } from '../shared/task-ipc/FeedbackRating';
  import type { Task } from '../shared/task-ipc/Task';
  import { duration, ease } from '../shared/motion';
  import {
    getReducedMotion, hidePanel, idle, native, publishActivity,
    setReducedMotion, watchReducedMotion, watchShell, type DemoActivity,
  } from '../shared/visual-host';
  import { scenarios } from './demo';
  import { nativeConversationApi, type ConversationApi } from './conversation-api';
  import { ConversationSync } from './conversations.svelte';
  import ReviewComposer from './ReviewComposer.svelte';
  import ReviewResult from './ReviewResult.svelte';
  import { nativeReviewApi, type ReviewApi } from './review-api';
  import { nativeTaskApi, type TaskApi } from './task-api';
  import { TaskSync, isTerminal, lastAttempt } from './task-sync.svelte';

  type View = 'conversation' | 'settings' | 'gallery';
  type Remedy = 'settings' | 'repeat' | 'edit';
  const NEW = '';
  let currentView = $state<View>('conversation');
  let gallery = $state<Promise<typeof import('./Gallery.svelte')>>();
  let settingsModule = $state<Promise<typeof import('./Settings.svelte')>>();
  let composer: { prepare(): Promise<void> } | undefined = $state();
  let viewport: HTMLElement | undefined = $state();
  let navigation = 0;
  let visible = $state(!native);
  let reduced = $state(false);
  let manualMotion = $state(getReducedMotion());
  let hostError = $state('');
  let patch = $state('');
  let objective = $state('');
  let sync = $state<TaskSync>();
  let review = $state<ReviewApi>();
  let settings = $state<AppSettingsView>();
  let conversations = $state<ConversationSync>();
  let selectedId = $state<string>();
  let retryOf = $state<Task>();
  let repeatError = $state(false);
  let chat = $state('');
  let chatField: HTMLTextAreaElement | undefined = $state();
  let confirmingDelete = $state(false);
  let deleteTasks = $state(false);
  let convNotice = $state(false);
  let convFailure = $state('');
  let currentRating = $state<FeedbackRating>();
  let feedbackError = $state('');
  let preview = $state<DemoActivity>();
  let selectedScenario = $state(0);

  let thread = $derived(conversations?.items.find((item) => item.id === conversations?.selected));

  let shown = $derived(selectedId === NEW ? undefined :
    sync?.tasks.find((task) => task.id === selectedId) ?? sync?.tasks.at(-1));
  let attempt = $derived(shown && lastAttempt(shown));
  let working = $derived(Boolean(attempt && !isTerminal(attempt.state)));
  let taskActivity = $derived<DemoActivity>(attempt ? { state: attempt.state, stage: attempt.stage } : idle);
  let activity = $derived(preview ?? taskActivity);
  let draft = $derived(attempt && working ? sync?.drafts[attempt.id] : undefined);
  /** Carga la valoración guardada del intento mostrado para marcar el botón activo. */
  $effect(() => {
    const taskId = shown?.id;
    const attemptId = shown && lastAttempt(shown)?.id;
    currentRating = undefined;
    feedbackError = '';
    if (!taskId || !attemptId || !native) return;
    invoke<{ rating: FeedbackRating; attempt_id: string }[]>('get_feedback', { taskId })
      .then((all) => {
        const found = [...all].reverse().find((item) => item.attempt_id === attemptId);
        if (shown?.id === taskId) currentRating = found?.rating;
      })
      .catch(() => { feedbackError = 'No se pudo leer la valoración.'; });
  });
  /** Guarda la valoración del intento completado; el backend deja una sola por intento. */
  async function saveRating(rating: FeedbackRating) {
    if (!shown || !attempt || attempt.state !== 'completed') return;
    feedbackError = '';
    try {
      const saved = await invoke<{ rating: FeedbackRating }>('save_feedback', {
        taskId: shown.id, attemptId: attempt.id, rating, reason: null,
      });
      currentRating = saved.rating;
    } catch {
      feedbackError = 'No se pudo guardar la valoración.';
    }
  }
  let history = $derived([...(sync?.tasks ?? [])].reverse());
  let previous = $derived(shown ? shown.attempts.slice(0, -1).reverse() : []);
  let detail = $derived(t(`scenario.detail.${activity.state === 'completed' && activity.warnings
    ? 'completed_warnings' : activity.stage ?? activity.state}`));
  let status = $derived(describe(activity));
  let urgent = $derived(activity.state === 'failed' || activity.state === 'interrupted');
  // Texto de la etapa actual: prefiere el mensaje localizable del último evento.
  let liveStatus = $derived.by(() => {
    const message = attempt && sync?.messages[attempt.id];
    return message ? eventMessage(message.key, message.args, status) : status;
  });

  const remedies: Record<ErrorCode, Remedy[]> = {
    auth_required: ['settings'], usage_limited: ['repeat'], provider_timeout: ['repeat'],
    provider_unavailable: ['repeat'], context_exceeded: ['edit'], content_rejected: ['edit', 'settings'],
    invalid_output: ['repeat'], attempt_timeout: ['repeat', 'edit'],
  };

  function describe(value: DemoActivity) {
    return value.stage ? t(`task.${value.stage}`)
      : value.state === 'completed' && value.warnings ? t('task.completed_warnings') : t(`task.${value.state}`);
  }
  const failure = (code: ErrorCode | null) => code ? lookup(`error.${code}`, undefined, t('failed.generic')) : t('failed.generic');
  const syncError = (code: string) => lookup(`error.${code}`, undefined, t('error.unknown'));

  $effect(() => {
    // Un cambio persistido reemplaza la vista previa manual del simulador.
    void taskActivity.state; void taskActivity.stage;
    preview = undefined;
  });

  onMount(() => {
    let current: TaskSync | undefined;
    let currentChats: ConversationSync | undefined;
    let closed = false;
    void (async () => {
      let tasks: TaskApi = nativeTaskApi;
      let reviews: ReviewApi = nativeReviewApi;
      let chats: ConversationApi = nativeConversationApi;
      if (!native) {
        const demo = (await import('./task-demo')).createDemoBackend();
        tasks = demo.tasks;
        reviews = demo.review;
        chats = demo.conversations;
      }
      if (closed) return;
      review = reviews;
      void reviews.getSettings().then((view) => {
        if (closed) return;
        settings = view;
        if (view.settings) setLanguage(view.settings.language);
      }).catch(() => { hostError = t('error.unknown'); });
      // El oyente de `conversation_message` se registra dentro de `start()`, antes de listar.
      currentChats = new ConversationSync(chats);
      conversations = currentChats;
      void currentChats.start();
      current = new TaskSync(tasks);
      sync = current;
      await current.start();
    })();
    const stopShell = watchShell('panel', {
      activity() { /* el panel proyecta tareas persistidas; el avatar recibe su estado del host */ },
      visibility(value) {
        const reopened = value && !visible;
        visible = value;
        if (reopened) {
          currentView = 'conversation';
          // UX-01: con el atajo, el campo principal de la vista queda listo para escribir.
          const selector = currentChats?.selected ? '#chat-input' : '#patch';
          void tick().then(() => viewport?.querySelector<HTMLElement>(selector)?.focus());
        }
      },
      error() { hostError = t('host.connect'); },
    });
    const stopMotion = watchReducedMotion((value) => reduced = value);
    return () => {
      closed = true;
      current?.stop();
      currentChats?.stop();
      stopShell();
      stopMotion();
    };
  });

  async function navigate(view: View) {
    if (view === currentView) return;
    const request = ++navigation;
    if (view === 'gallery') gallery ??= import('./Gallery.svelte');
    if (view === 'settings') settingsModule ??= import('./Settings.svelte');
    const apply = async () => {
      if (request !== navigation) return;
      currentView = view;
      await tick();
    };
    if (!reduced && document.startViewTransition) {
      const transition = document.startViewTransition(apply);
      await transition.finished.catch(() => {});
    } else {
      await apply();
      if (!reduced) {
        viewport?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: duration.base, easing: ease.out });
      }
    }
    if (request === navigation) viewport?.querySelector<HTMLElement>('h1')?.focus();
  }

  function newReview() {
    selectedId = NEW;
    retryOf = undefined;
    repeatError = false;
    void tick().then(() => viewport?.querySelector<HTMLElement>('#patch')?.focus());
  }

  function pickConversation(id: string) {
    confirmingDelete = false;
    convNotice = false;
    convFailure = '';
    void conversations?.select(id);
  }

  function startConversation() {
    confirmingDelete = false;
    convNotice = false;
    convFailure = '';
    void conversations?.create();
  }

  async function sendMessage(event: SubmitEvent) {
    event.preventDefault();
    const text = chat;
    if (!text.trim() || !conversations || conversations.sending) return;
    if (await conversations.send(text)) {
      chat = '';
      await tick();
      chatField?.focus();
    }
  }

  async function confirmDelete() {
    const id = conversations?.selected;
    if (!id || !conversations) return;
    convNotice = false;
    convFailure = '';
    const failure = await conversations.remove(id, deleteTasks);
    if (!failure) {
      confirmingDelete = false;
      deleteTasks = false;
      return;
    }
    // `busy`: el confirm queda abierto para reintentar o conservar.
    if (failure === 'busy') convNotice = true;
    else convFailure = failure;
  }

  /**
   * «Repetir revisión»: prepara un plan nuevo con el mismo diff y lo envía como reintento
   * de la misma tarea (`retry_task`). El `task_input` nuevo viaja sin modificaciones.
   */
  async function repeat() {
    const task = shown;
    if (!task || !review) return;
    if (!patch.trim()) {
      repeatError = true;
      return;
    }
    repeatError = false;
    retryOf = task;
    selectedId = NEW;
    await tick();
    await composer?.prepare();
  }

  function remedy(kind: Remedy) {
    if (kind === 'settings') void navigate('settings');
    else if (kind === 'repeat') void repeat();
    else newReview();
  }

  function previewScenario(index: number) {
    selectedScenario = index;
    preview = scenarios[index].activity;
    if (!native) void publishActivity(scenarios[index].activity);
  }

  async function dismiss() {
    try {
      await hidePanel();
    } catch {
      hostError = t('host.hide');
    }
  }
</script>

<svelte:window onkeydown={(event) => {
  if (native && event.key === 'Escape' && !event.defaultPrevented && !document.querySelector('dialog:modal')) void dismiss();
}}/>

<div class="workspace" class:shown={visible} data-motion={!reduced}>
  <header class="top" data-tauri-drag-region={native ? '' : undefined}>
    <div class="brand" data-tauri-drag-region={native ? '' : undefined}>
      <span class="brand-mark" aria-hidden="true" data-tauri-drag-region={native ? '' : undefined}>✦</span>
      <span data-tauri-drag-region={native ? '' : undefined}>Boetos</span>
    </div>
    <span class="prototype" data-tauri-drag-region={native ? '' : undefined}><span aria-hidden="true" data-tauri-drag-region={native ? '' : undefined}></span> {native ? t('top.native') : t('top.demo')}</span>
    {#if native}<button class="icon-button" aria-label={t('top.hide')} onclick={dismiss}>×</button>{/if}
  </header>

  <nav class="views" aria-label={t('nav.aria')}>
    <button data-testid="panel:tab-conversation" aria-current={currentView === 'conversation' ? 'page' : undefined} onclick={() => navigate('conversation')}>
      <span aria-hidden="true">◈</span> {t('nav.conversation')}
    </button>
    <button data-testid="panel:tab-settings" aria-current={currentView === 'settings' ? 'page' : undefined} onclick={() => navigate('settings')}>
      <span aria-hidden="true">⚙</span> {t('nav.settings')}
    </button>
    <button aria-current={currentView === 'gallery' ? 'page' : undefined} onclick={() => navigate('gallery')}>
      <span aria-hidden="true">▤</span> {t('nav.gallery')}
    </button>
  </nav>

  <div class="sr-only" aria-live="polite" aria-atomic="true">{!urgent ? status : ''}</div>
  <div class="sr-only" aria-live="assertive" aria-atomic="true">{urgent ? `${status}. ${detail}` : ''}</div>
  {#if hostError}<p class="host-error" role="alert">{hostError}</p>{/if}

  <main bind:this={viewport}>
    {#if currentView === 'conversation'}
      <div class="conversation-layout">
        <section class="conversation" aria-labelledby="conversation-heading">
          <div class="intro">
            <div class="robot-glyph"><Robot pose={animationFor(activity)} visible={false} reduced/></div>
            <h1 id="conversation-heading" tabindex="-1">{t('intro.title')}</h1>
            <p>{t('intro.lead')}</p>
          </div>

          {#if sync?.error}
            <p class="host-error inline" role="alert">
              {syncError(sync.error)}
              {#if sync.error === 'retry_input_mismatch'}
                <button type="button" class="link" onclick={() => { sync?.dismiss(); newReview(); }}>{t('action.new')}</button>
              {/if}
            </p>
          {/if}
          {#if repeatError}
            <p class="host-error inline" role="alert">
              {t('repeat.missing')}
              <button type="button" class="link" onclick={newReview}>{t('action.new')}</button>
            </p>
          {/if}

          {#if conversations?.selected}
            <section class="thread" aria-labelledby="thread-title">
              <div class="thread-head">
                <h3 id="thread-title">{thread?.title}</h3>
                <button type="button" class="link" onclick={() => { confirmingDelete = true; deleteTasks = false; }}>{t('conv.delete')}</button>
              </div>
              {#if confirmingDelete}
                <div class="confirm" role="group" aria-label={t('conv.deleteConfirm')}>
                  <p>{t('conv.deleteConfirm')} {t('conv.deleteKeep')}</p>
                  <label class="check-label">
                    <input type="checkbox" bind:checked={deleteTasks}/>
                    {t('conv.deleteTasks')}
                  </label>
                  <div class="actions">
                    <button type="button" class="secondary" onclick={confirmDelete}>{t('conv.deleteYes')}</button>
                    <button type="button" class="secondary" onclick={() => confirmingDelete = false}>{t('conv.deleteNo')}</button>
                  </div>
                </div>
              {/if}
              {#if convNotice}<p class="host-error inline" role="alert">{t('conv.busy')}</p>{/if}
              {#if convFailure}<p class="host-error inline" role="alert">{syncError(convFailure)}</p>{/if}
              {#if conversations.messages.length}
                <ul class="messages" data-testid="panel:message-list">
                  {#each conversations.messages as message (message.id)}
                    <li data-role={message.role}>
                      <span class="small-label">{message.role === 'user' ? t('you') : t('conv.assistant')}</span>
                      {#if message.role === 'assistant'}
                        <Markdown source={message.content}/>
                      {:else}
                        <p class="content">{message.content}</p>
                      {/if}
                    </li>
                  {/each}
                </ul>
              {:else if !conversations.replying}
                <p class="note">{t('conv.emptyThread')}</p>
              {/if}
              {#if conversations.replying}
                <div class="reply-draft" role="status" aria-live="polite" data-testid="panel:chat-draft">
                  <span class="small-label">{t('conv.assistant')}</span>
                  <p class="content">{conversations.draft || t('conv.thinking')}</p>
                  <button type="button" class="link" onclick={() => conversations?.cancelReply()}>{t('conv.stop')}</button>
                </div>
              {/if}
              <form class="composer" onsubmit={sendMessage}>
                <label class="sr-only" for="chat-input">{t('conv.placeholder')}</label>
                <textarea id="chat-input" bind:this={chatField} bind:value={chat} rows="2"
                  placeholder={t('conv.placeholder')}></textarea>
                <button class="primary" disabled={!chat.trim() || conversations.sending}>{t('conv.send')}</button>
              </form>
              <p class="note">{t('conv.attached')}</p>
            </section>
          {/if}

          {#if shown && attempt}
            <div class="transcript">
              <p class="submitted"><span>{t('you')}</span>{shown.objective}</p>
              <div class="draft" data-kind={working ? 'draft' : attempt.state} data-testid={working ? undefined : 'panel:result'}>
                {#if working}
                  <div class="draft-label">{t('draft.label')} · {liveStatus}</div>
                  <p class="note">{t('draft.note')}</p>
                  <p class="draft-text" data-testid="panel:stream-draft">{draft || t('draft.empty')}</p>
                {:else if attempt.state === 'completed' && attempt.result}
                  <div class="draft-label">{t('result.label')}</div>
                  <ReviewResult result={attempt.result}/>
                  <div class="feedback">
                    <button type="button" class="secondary" data-testid="panel:feedback-up"
                      aria-pressed={currentRating === 'up'} disabled={!native}
                      onclick={() => saveRating('up')}>👍</button>
                    <button type="button" class="secondary" data-testid="panel:feedback-down"
                      aria-pressed={currentRating === 'down'} disabled={!native}
                      onclick={() => saveRating('down')}>👎</button>
                    {#if feedbackError}<p class="note">{feedbackError}</p>{/if}
                  </div>
                {:else if attempt.state === 'completed'}
                  <div class="draft-label">{t('result.label')}</div>
                  <p>{t('result.loading')}</p>
                {:else if attempt.state === 'failed'}
                  <div class="draft-label">{t('failed.label')}</div>
                  <p>{failure(attempt.error_code)}</p>
                {:else if attempt.state === 'cancelled'}
                  <div class="draft-label">{t('cancelled.label')}</div>
                  <p>{t('cancelled.body')}</p>
                {:else}
                  <div class="draft-label">{t('interrupted.label')}</div>
                  <p>{t('interrupted.body')}</p>
                {/if}
              </div>
              {#if previous.length}
                <ul class="attempts" aria-label={t('attempts.aria')}>
                  {#each previous as old (old.id)}
                    <li>{t('attempts.item', { n: old.number, state: t(`task.${old.state}`) })}{old.error_code ? ` · ${failure(old.error_code)}` : ''}</li>
                  {/each}
                </ul>
              {/if}
              <div class="actions">
                {#if working}
                  <button type="button" data-testid="panel:cancel-task" class="secondary" disabled={attempt.state === 'cancelling' || sync?.pending}
                    onclick={() => sync?.cancel(shown!)}>{t('action.cancel')}</button>
                {:else}
                  {#each attempt.state === 'failed' && attempt.error_code ? remedies[attempt.error_code] : ['repeat'] as kind (kind)}
                    <button type="button" class="secondary" disabled={Boolean(sync?.active) || sync?.pending}
                      onclick={() => remedy(kind as Remedy)}>
                      {kind === 'settings' ? t('action.settings') : kind === 'edit' ? t('action.edit') : t('action.repeat')}
                    </button>
                  {/each}
                {/if}
              </div>
            </div>
          {:else if review && sync}
            <ReviewComposer bind:this={composer} {review} {sync} {settings} {retryOf} bind:patch bind:objective
              onstart={(id) => { selectedId = id; retryOf = undefined; conversations?.attach(id); }}
              onabort={() => retryOf = undefined}
              onsettings={() => navigate('settings')}/>
          {/if}
        </section>

        <aside class="simulator" aria-labelledby="history-heading">
          <section aria-labelledby="conv-heading">
            <h2 id="conv-heading">{t('conv.title')}</h2>
            <button type="button" class="secondary new-task" onclick={startConversation}>{t('conv.new')}</button>
            {#if conversations?.items.length}
              <ul class="history conv-list" data-testid="panel:conversation-list">
                {#each conversations.items as conversation (conversation.id)}
                  <li>
                    <button type="button" aria-current={conversation.id === conversations?.selected ? 'true' : undefined}
                      aria-label={t('conv.open', { title: conversation.title })}
                      onclick={() => pickConversation(conversation.id)}>
                      <span class="history-title">{conversation.title}</span>
                    </button>
                  </li>
                {/each}
              </ul>
            {:else if conversations?.ready}
              <p>{t('conv.empty')}</p>
            {/if}
          </section>

          <h2 id="history-heading">{t('history.title')}</h2>
          <button type="button" class="secondary new-task" onclick={newReview}>{t('action.new')}</button>
          {#if history.length}
            <ul class="history" data-testid="panel:task-list">
              {#each history as task (task.id)}
                {@const last = lastAttempt(task)}
                <li>
                  <button type="button" aria-current={task.id === shown?.id ? 'true' : undefined}
                    onclick={() => selectedId = task.id}>
                    <span class="history-title">{task.objective}</span>
                    <span class="small-label">{last ? t(`task.${last.state}`) : ''}{task.attempts.length > 1 ? ` · ${t('history.attempts', { n: task.attempts.length })}` : ''}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {:else}
            <p>{t('history.empty')}</p>
          {/if}

          <div class="status-card">
            <span class="status-icon" data-state={activity.state} aria-hidden="true">
              {urgent ? '!' : activity.state === 'completed' ? '✓' : '✦'}
            </span>
            <div><span class="small-label">{t('status.current')}</span><strong data-testid="panel:activity-state">{status}</strong></div>
          </div>
          <p class="status-detail">{detail}</p>

          {#if !native}
            <label for="scenario">{t('avatar.preview')}</label>
            <select id="scenario" value={selectedScenario} onchange={(event) => previewScenario(event.currentTarget.selectedIndex)}>
              {#each scenarios as scenario, index (scenario.key)}
                <option value={index}>{t(`task.${scenario.key}`)}</option>
              {/each}
            </select>
          {/if}
          <label class="check-label">
            <input type="checkbox" checked={manualMotion} onchange={(event) => {
              manualMotion = event.currentTarget.checked;
              setReducedMotion(manualMotion);
            }}/>
            {t('motion.reduced')}
          </label>
          {#if !native}
            <a href="./avatar.html" target="boetos-avatar">{t('avatar.open')}</a>
          {/if}
        </aside>
      </div>
    {:else if currentView === 'settings'}
      {#await settingsModule}
        <p class="gallery-page">{t('settings.loading')}</p>
      {:then module}
        {#if module && review && settings}
          <module.default {review} view={settings} onchange={(view) => settings = view}/>
        {:else}
          <p class="gallery-page">{t('settings.loading')}</p>
        {/if}
      {:catch}
        <p class="gallery-page" role="alert">{t('error.unknown')}</p>
      {/await}
    {:else}
      <section class="gallery-page" aria-labelledby="gallery-heading">
        <h1 id="gallery-heading" tabindex="-1">{t('nav.gallery')}</h1>
        <p class="gallery-intro">{t('gallery.intro')}</p>
        {#await gallery}
          <p>{t('gallery.loading')}</p>
        {:then module}
          {#if module}<module.default {visible} {reduced}/>{/if}
        {:catch}
          <p role="alert">{t('gallery.error')}</p>
        {/await}
      </section>
    {/if}
  </main>
</div>

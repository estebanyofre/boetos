<script lang="ts">
  import Btn from '../shared/Btn.svelte';
  import { tick } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { eventMessage, lookup, t } from '../shared/i18n.svelte';
  import type { AppSettingsView } from '../shared/ipc.generated';
  import type { ErrorCode } from '../shared/task-ipc/ErrorCode';
  import type { FeedbackRating } from '../shared/task-ipc/FeedbackRating';
  import type { Task } from '../shared/task-ipc/Task';
  import { idle, native, type DemoActivity } from '../shared/visual-host';
  import type { ConversationSync } from './conversations.svelte';
  import ReviewComposer from './ReviewComposer.svelte';
  import ReviewResult from './ReviewResult.svelte';
  import type { ReviewApi } from './review-api';
  import { TaskSync, isTerminal, lastAttempt } from './task-sync.svelte';

  /**
   * Revisión de diffs: pegar un cambio y obtener un resumen con riesgos y referencias.
   * Vive en Ajustes; la pantalla principal es solo la conversación.
   */
  let { review, sync, settings, conversations, onsettings }: {
    review: ReviewApi | undefined;
    sync: TaskSync | undefined;
    settings: AppSettingsView | undefined;
    conversations: ConversationSync | undefined;
    onsettings: () => void;
  } = $props();

  type Remedy = 'settings' | 'repeat' | 'edit';
  const NEW = '';
  let composer: { prepare(): Promise<void> } | undefined = $state();
  let patch = $state('');
  let objective = $state('');
  let selectedId = $state<string>();
  let retryOf = $state<Task>();
  let repeatError = $state(false);
  let currentRating = $state<FeedbackRating>();
  let feedbackError = $state('');

  let shown = $derived(selectedId === NEW ? undefined :
    sync?.tasks.find((task) => task.id === selectedId) ?? sync?.tasks.at(-1));
  let attempt = $derived(shown && lastAttempt(shown));
  let working = $derived(Boolean(attempt && !isTerminal(attempt.state)));
  let activity = $derived<DemoActivity>(attempt ? { state: attempt.state, stage: attempt.stage } : idle);
  let draft = $derived(attempt && working ? sync?.drafts[attempt.id] : undefined);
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

  function newReview() {
    selectedId = NEW;
    retryOf = undefined;
    repeatError = false;
    void tick().then(() => document.querySelector<HTMLElement>('#patch')?.focus());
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
    if (kind === 'settings') onsettings();
    else if (kind === 'repeat') void repeat();
    else newReview();
  }
</script>

<section class="review-pane" aria-label={t('tab.review')}>
  <div class="sr-only" aria-live="polite" aria-atomic="true">{!urgent ? status : ''}</div>
  <div class="sr-only" aria-live="assertive" aria-atomic="true">{urgent ? `${status}. ${detail}` : ''}</div>

  <p class="help">{t('review.lead')}</p>

  {#if sync?.error}
    <p class="host-error inline" role="alert">
      {syncError(sync.error)}
      {#if sync.error === 'retry_input_mismatch'}
        <Btn icon="plus" label={t('action.new')} variant="plain" type="button" onclick={() => { sync?.dismiss(); newReview(); }} />
      {/if}
    </p>
  {/if}
  {#if repeatError}
    <p class="host-error inline" role="alert">
      {t('repeat.missing')}
      <Btn icon="plus" label={t('action.new')} variant="plain" type="button" onclick={newReview} />
    </p>
  {/if}

  {#if history.length}
    <div class="head">
      <h2 id="review-pane-title">{t('history.title')}</h2>
      <Btn icon="plus" label={t('action.new')} onclick={newReview} />
    </div>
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
    {#if sync?.historyBefore}
      <Btn icon="history" label={t('history.older')} disabled={sync.historyPending}
        onclick={() => void sync?.loadHistory()} />
    {/if}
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
          <Btn icon="stop" label={t('action.cancel')} variant="outline" type="button" data-testid="panel:cancel-task" disabled={attempt.state === 'cancelling' || sync?.pending}
            onclick={() => sync?.cancel(shown!)} />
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
      onsettings={onsettings}/>
  {/if}
</section>

<style>
  .review-pane { display: grid; gap: 10px; padding-bottom: 18px; border-bottom: 1px solid var(--line); margin-bottom: 8px; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h2 { margin: 0; font-size: 1rem; }
  .help { margin: 0; color: var(--muted); font-size: .82rem; }
</style>

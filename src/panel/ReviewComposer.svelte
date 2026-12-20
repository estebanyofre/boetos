<script lang="ts">
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import { onMount } from 'svelte';
  import type { AppSettingsView, ReviewPlanView } from '../shared/ipc.generated';
  import type { Task } from '../shared/task-ipc/Task';
  import { lookup, t, type MessageKey } from '../shared/i18n.svelte';
  import { sampleDiff } from './demo';
  import { errorCode } from './task-api';
  import type { ReviewApi } from './review-api';
  import type { TaskSync } from './task-sync.svelte';

  let {
    review, sync, settings, onstart, onabort, onsettings, retryOf = undefined,
    patch = $bindable(''), objective = $bindable(''),
  }: {
    review: ReviewApi;
    sync: TaskSync;
    settings: AppSettingsView | undefined;
    onstart: (taskId: string) => void;
    /** Se avisó al descartar el plan de un reintento: vuelve al modo tarea nueva. */
    onabort: () => void;
    onsettings: () => void;
    /** Tarea que se repite: al enviar usa `retry_task` con el `task_input` nuevo, sin tocarlo. */
    retryOf?: Task;
    patch?: string;
    objective?: string;
  } = $props();

  const MAX_FILE_BYTES = 8 * 1024 * 1024;
  let plan = $state<ReviewPlanView>();
  let preparing = $state(false);
  let expired = $state(false);
  let error = $state<string>();
  let patchField: HTMLTextAreaElement | undefined = $state();
  let timer: number | undefined;

  let credentialSaved = $derived(settings?.credential_saved ?? false);
  let remote = $derived(plan?.destination.kind === 'remote');
  let blocked = $derived(Boolean(sync.active) || sync.pending);
  let canSend = $derived(Boolean(plan) && !expired && !blocked && (!remote || credentialSaved));
  let truncatedFiles = $derived(plan ? plan.groups.some((g) => g.files.some((f) => f.truncated)) ||
    plan.omissions.some((o) => o.reason === 'hunk_truncated') : false);
  let needsSettings = $derived(error === 'auth_required' || error === 'settings_incomplete' || error === 'invalid_settings');

  /** Prepara el plan con el diff actual; en un reintento conserva el objetivo original. */
  export async function prepare() {
    if (preparing || blocked) return;
    if (!patch.trim()) {
      patchField?.focus();
      return;
    }
    preparing = true;
    error = undefined;
    try {
      const text = retryOf ? retryOf.objective : objective.trim() || undefined;
      const prepared = await review.prepareReview(patch, text);
      clearTimeout(timer);
      expired = false;
      plan = prepared;
      timer = window.setTimeout(() => expired = true, prepared.expires_in_secs * 1000);
    } catch (failure) {
      error = errorCode(failure) ?? 'unknown';
    } finally {
      preparing = false;
    }
  }

  async function discard() {
    const current = plan;
    plan = undefined;
    clearTimeout(timer);
    expired = false;
    if (retryOf) onabort();
    if (current) await review.discardPlan(current.plan_id).catch(() => {});
  }

  async function send() {
    if (!plan || !canSend) return;
    // `task_input` viaja tal cual: el panel nunca arma ni modifica el payload.
    const id = retryOf ? await sync.retry(retryOf.id, plan.task_input) : await sync.submit(plan.task_input);
    if (!id) return;
    plan = undefined;
    clearTimeout(timer);
    onstart(id);
  }

  async function load(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = '';
    if (!file) return;
    if (file.size > MAX_FILE_BYTES) {
      error = 'invalid_patch';
      return;
    }
    try {
      patch = await file.text();
      error = undefined;
    } catch {
      error = 'file';
    }
  }

  onMount(() => () => {
    clearTimeout(timer);
    if (plan) void review.discardPlan(plan.plan_id).catch(() => {});
  });

  const destination = (view: ReviewPlanView) => {
    const endpoint = view.destination.endpoint ?? '';
    return view.destination.kind === 'offline' ? t('privacy.dest.offline')
      : view.destination.kind === 'local' ? t('privacy.dest.local', { endpoint })
      : t('privacy.dest.remote', { endpoint });
  };
</script>

<section class="review" aria-labelledby="review-title">
  <h2 id="review-title">{retryOf ? t('action.repeat') : t('review.title')}</h2>
  {#if retryOf}<p class="note">{t('privacy.lead')}</p>{/if}
  {#if error}
    <p class="host-error inline" role="alert">
      {error === 'file' ? t('review.fileError') : lookup(`error.${error}`, undefined, t('error.unknown'))}
      {#if needsSettings}
        <Btn icon="settings" label={t('action.settings')} variant="plain" type="button" onclick={onsettings} />
      {/if}
    </p>
  {/if}

  {#if plan}
    <div class="privacy" data-testid="panel:privacy-view" aria-labelledby="privacy-title">
      <h3 id="privacy-title">{t('privacy.title')}</h3>
      <p class="privacy-lead">{t('privacy.lead')}</p>

      <p class="destination" data-kind={plan.destination.kind}>
        <span class="small-label">{t('privacy.destination')}</span>
        <strong>{destination(plan)}</strong>
      </p>
      <dl class="facts">
        <div><dt>{t('privacy.provider')}</dt><dd>{plan.provider}</dd></div>
        <div><dt>{t('privacy.model')}</dt><dd>{plan.model}</dd></div>
        <div><dt>{t('privacy.prompt')}</dt><dd>{plan.prompt_version}</dd></div>
      </dl>
      <p class="tokens">{t('privacy.tokens', { n: plan.estimated_tokens, max: plan.context_window })}</p>

      {#if plan.groups.length}
        <h4>{t('privacy.groups')}</h4>
        {#each plan.groups as group (group.index)}
          <div class="group">
            <p class="group-title">{t('privacy.group', { n: group.index + 1, tokens: group.estimated_tokens })}</p>
            <ul class="manifest">
              {#each group.files as file (file.id + file.path)}
                <li>
                  <code>{file.id}</code>
                  <span class="path">{file.from_path ? `${file.from_path} → ` : ''}{file.path}</span>
                  <span class="small-label">{t(`change.${file.change}`)} · +{file.added_lines} −{file.removed_lines}</span>
                  {#if file.truncated}<span class="badge">{t('privacy.truncated')}</span>{/if}
                </li>
              {/each}
            </ul>
          </div>
        {/each}
      {:else}
        <p class="note">{t('privacy.nothing')}</p>
      {/if}
      {#if truncatedFiles}<p class="note">{t('privacy.truncatedNote')}</p>{/if}

      <h4>{plan.omissions.length ? t('privacy.omissions', { n: plan.omissions.length }) : t('privacy.omissionNone')}</h4>
      {#if plan.omissions.length}
        <ul class="manifest omitted">
          {#each plan.omissions as omission, index (index)}
            <li>
              <span class="path">{omission.path}</span>
              <span class="small-label">{t(`omission.${omission.reason}`)}{omission.reference ? ` · ${omission.reference}` : ''}</span>
            </li>
          {/each}
        </ul>
      {/if}

      <p class="credential" data-saved={credentialSaved}>
        {#if plan.destination.kind !== 'remote'}
          {t('privacy.credential.notNeeded')}
        {:else if credentialSaved}
          {t('privacy.credential.saved')}
        {:else}
          {t('privacy.credential.missing')}
          <Btn icon="settings" label={t('action.settings')} variant="plain" type="button" onclick={onsettings} />
        {/if}
      </p>
      <p class="note">{expired ? t('privacy.expired') : t('privacy.expires', { n: Math.max(1, Math.round(plan.expires_in_secs / 60)) })}</p>

      <div class="actions">
        <Btn icon="send" variant="solid" type="button" data-testid="panel:start-task" disabled={!canSend} onclick={send}
          label={sync.pending ? t('privacy.sending') : t('privacy.send')} />
        <Btn icon="close" label={t('privacy.discard')} variant="outline" type="button" data-testid="panel:discard-plan" onclick={discard} />
      </div>
    </div>
  {:else}
    <label for="patch">{t('review.patch')}</label>
    <textarea id="patch" data-testid="panel:diff-input" class="patch" bind:this={patchField} bind:value={patch} rows="6" spellcheck="false"
      placeholder={t('review.patchPlaceholder')}></textarea>
    <div class="row">
      <label class="icon-btn outline file-button" title={t('review.load')}>
        <Icon name="upload" />
        <input type="file" aria-label={t('review.load')} accept=".diff,.patch,.txt,text/plain" onchange={load}/>
      </label>
      <Btn icon="file" label={t('review.sample')} variant="outline" type="button" onclick={() => patch = sampleDiff} />
    </div>
    <label for="objective">{t('review.objective')}</label>
    <input id="objective" data-testid="panel:objective-input" class="text-field" type="text" bind:value={objective} maxlength="300" autocomplete="off"/>
    <div class="actions">
      <Btn icon="eye" variant="solid" type="button" data-testid="panel:prepare-review" disabled={!patch.trim() || preparing || blocked} onclick={prepare}
        label={preparing ? t('review.preparing') : blocked ? t('review.busy') : t('review.prepare')} />
    </div>
    <p class="note">{t('review.note')}</p>
  {/if}
</section>

<style>
  .review { display: grid; gap: 8px; margin-top: 18px; }
  h2 { margin: 0; font-size: 1.1rem; }
  h3 { margin: 0; font-size: 1rem; }
  h4 { margin: 10px 0 2px; font-size: .86rem; }
  .patch, .text-field {
    width: 100%; color: var(--ink); background: var(--surface); border: 1px solid var(--outline);
    border-radius: 8px; padding: 8px; font: inherit;
  }
  .patch { font-family: ui-monospace, Consolas, monospace; font-size: .8rem; resize: vertical; }
  .row, .actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .file-button { cursor: pointer; position: relative; }
  .file-button input { position: absolute; inset: 0; opacity: 0; cursor: pointer; width: 100%; }
  .file-button:focus-within { outline: 2px solid var(--aqua); outline-offset: 3px; }
  .privacy { display: grid; gap: 6px; border: 1px solid var(--outline); border-radius: 10px; padding: 14px; background: var(--field); }
  .privacy-lead, .note { margin: 0; font-size: .82rem; color: var(--muted); }
  .destination { margin: 4px 0; display: grid; }
  .destination[data-kind='remote'] strong { color: #ffdc91; }
  .facts { display: flex; flex-wrap: wrap; gap: 4px 18px; margin: 0; font-size: .82rem; }
  .facts div { display: flex; gap: 6px; }
  .facts dt { color: var(--muted); }
  .facts dd { margin: 0; }
  .tokens { margin: 0; font-size: .82rem; }
  .group-title { margin: 4px 0 2px; font-size: .82rem; color: var(--muted); }
  .manifest { list-style: none; margin: 0; padding: 0; display: grid; gap: 3px; font-size: .82rem; }
  .manifest li { display: flex; flex-wrap: wrap; gap: 2px 8px; align-items: baseline; }
  .path { overflow-wrap: anywhere; }
  code { font-family: ui-monospace, Consolas, monospace; color: var(--aqua); font-size: .78rem; }
  .badge { font-size: .72rem; padding: 0 6px; border: 1px solid #ffdc91; color: #ffdc91; border-radius: 9px; }
  .omitted .path { color: var(--muted); }
  .credential { margin: 6px 0 0; font-size: .82rem; }
  .credential[data-saved='false'] { color: #ffdc91; }
</style>

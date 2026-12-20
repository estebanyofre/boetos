<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { cubicOut } from 'svelte/easing';
  import { prefersReducedMotion } from 'svelte/motion';
  import { fly } from 'svelte/transition';
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import { duration } from '../shared/motion';
  import {
    FREE_OPTION_ID, buildAnswers, isAnswered,
    type AnswerBlock, type BlockStatus, type Pick, type Question, type QuestionBlock,
  } from '../shared/questions';

  /**
   * Bloque de preguntas del agente, paso a paso: una pregunta por vez con sus opciones
   * (radio si es de selección simple, casilla si es múltiple) y al final siempre la respuesta
   * libre. Atrás/adelante conservan lo elegido; tras la última pregunta hay un resumen con
   * «Enviar respuestas», que entrega todo junto por `onsubmit` (devuelve `true` si se envió).
   * Lo elegido se guarda en `localStorage` mientras el bloque está pendiente, para no perderlo
   * al cerrar el panel. `status` dice si ya se respondió o se descartó (solo lectura) y
   * `disabled` congela el flujo mientras el agente está respondiendo.
   */
  let { block, status = { status: 'pending' }, disabled = false, onsubmit }: {
    block: QuestionBlock;
    status?: BlockStatus;
    disabled?: boolean;
    onsubmit?: (answers: AnswerBlock) => Promise<boolean> | boolean;
  } = $props();

  type Draft = { step: number; picks: Record<string, Pick> };
  const storageKey = (id: string) => `boetos:ask:${id}`;

  /** Borrador guardado; uno roto o de otro formato se ignora. */
  function restore(id: string, total: number): Draft {
    try {
      const saved = JSON.parse(localStorage.getItem(storageKey(id)) ?? 'null') as Draft | null;
      if (saved && typeof saved.step === 'number' && saved.picks && typeof saved.picks === 'object') {
        return { step: Math.max(0, Math.min(saved.step, total)), picks: saved.picks };
      }
    } catch { /* sin borrador */ }
    return { step: 0, picks: {} };
  }

  const initial = untrack(() => restore(block.id, block.questions.length));
  let step = $state(initial.step);
  let picks = $state<Record<string, Pick>>(initial.picks);
  let direction = $state(1);
  let sending = $state(false);
  let warned = $state(false);
  let root = $state<HTMLElement>();

  const total = $derived(block.questions.length);
  const onSummary = $derived(step >= total);
  const current = $derived(block.questions[Math.min(step, total - 1)]);
  const currentPick = $derived(picks[current.id] ?? { ids: [], other: '' });
  const firstOpen = $derived.by(() => {
    const index = block.questions.findIndex((q) => !isAnswered(picks[q.id]));
    return index < 0 ? total : index;
  });
  const live = $derived(status.status === 'pending' && !disabled && !sending);
  const uid = $derived(`qf-${block.id}`);

  $effect(() => {
    const key = storageKey(block.id);
    if (status.status !== 'pending') localStorage.removeItem(key);
    else localStorage.setItem(key, JSON.stringify({ step, picks }));
  });

  const pickOf = (q: Question): Pick => picks[q.id] ?? { ids: [], other: '' };

  /** Marca o desmarca una opción; en selección simple, marcar reemplaza a la anterior. */
  function toggle(q: Question, optionId: string, on = !pickOf(q).ids.includes(optionId)) {
    const previous = pickOf(q);
    const rest = previous.ids.filter((id) => id !== optionId);
    const ids = on ? (q.multiple ? [...rest, optionId] : [optionId]) : rest;
    picks = { ...picks, [q.id]: { ...previous, ids } };
    warned = false;
  }

  /** Escribir en la respuesta libre la marca sola (en simple, desmarca las demás). */
  function writeOther(q: Question, text: string) {
    const previous = pickOf(q);
    const marked = previous.ids.includes(FREE_OPTION_ID);
    const ids = text.trim() && !marked ? (q.multiple ? [...previous.ids, FREE_OPTION_ID] : [FREE_OPTION_ID]) : previous.ids;
    picks = { ...picks, [q.id]: { ids, other: text } };
    warned = false;
  }

  async function focusOther() {
    await tick();
    root?.querySelector<HTMLTextAreaElement>('.qf-other-field')?.focus();
  }

  /** Cambia de paso y lleva el foco al título, para que el lector de pantalla lo anuncie. */
  async function go(target: number) {
    if (target === step || target < 0 || target > total) return;
    direction = target > step ? 1 : -1;
    step = target;
    warned = false;
    await tick();
    root?.querySelector<HTMLElement>('.qf-title')?.focus({ preventScroll: true });
  }

  function next() {
    if (onSummary) return void submit();
    if (!isAnswered(currentPick)) {
      warned = true;
      return;
    }
    void go(step + 1);
  }

  async function submit() {
    if (!live || firstOpen < total || !onsubmit) return;
    sending = true;
    try {
      if (await onsubmit(buildAnswers(block, picks))) localStorage.removeItem(storageKey(block.id));
    } finally {
      sending = false;
    }
  }

  /** 1–9 elige, Enter sigue (Ctrl+Enter dentro del texto libre), Alt+←/→ navega. */
  function keydown(event: KeyboardEvent) {
    if (!live) return;
    const target = event.target as HTMLElement;
    const typing = target.tagName === 'TEXTAREA';
    if (event.altKey && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
      event.preventDefault();
      if (event.key === 'ArrowLeft') void go(step - 1);
      else next();
      return;
    }
    if (event.key === 'Enter' && !event.shiftKey && (!typing || event.ctrlKey || event.metaKey) && target.tagName !== 'BUTTON') {
      event.preventDefault();
      next();
      return;
    }
    if (!typing && !onSummary && !event.ctrlKey && !event.metaKey && !event.altKey && /^[1-9]$/.test(event.key)) {
      const option = current.options[Number(event.key) - 1];
      if (!option) return;
      event.preventDefault();
      toggle(current, option.id, current.multiple ? undefined : true);
      if (option.free) void focusOther();
    }
  }

  /** Respuesta en una línea: opciones elegidas y, entre comillas, el texto libre. */
  function summarize(selected: string[], other: string): string {
    const parts = [...selected, ...(other.trim() ? [`«${other.trim()}»`] : [])];
    return parts.length ? parts.join(' · ') : t('ask.noAnswer');
  }
  const answerOf = (q: Question) => {
    const built = buildAnswers(block, picks).answers.find((a) => a.id === q.id);
    return summarize(built?.selected ?? [], built?.other ?? '');
  };
  const headerOf = (q: Question, index: number) => q.header || t('ask.questionN', { n: index + 1 });

  const enter = (_node: Element) => fly(_node, {
    x: prefersReducedMotion.current ? 0 : 28 * direction,
    duration: prefersReducedMotion.current ? 0 : duration.base,
    easing: cubicOut,
  });
</script>

{#if status.status === 'answered'}
  <section class="qflow done" aria-label={t('ask.label')} data-testid="ask:answered">
    <header class="qf-head">
      <span class="qf-badge ok"><Icon name="check" size={14} />{t('ask.answered')}</span>
    </header>
    <ol class="qf-recap">
      {#each block.questions as q, index (q.id)}
        {@const answer = status.answers.answers.find((a) => a.id === q.id)}
        <li>
          <span class="qf-recap-head">{headerOf(q, index)}</span>
          <span class="qf-recap-q">{q.question}</span>
          <span class="qf-recap-a">{summarize(answer?.selected ?? [], answer?.other ?? '')}</span>
        </li>
      {/each}
    </ol>
  </section>
{:else if status.status === 'dismissed'}
  <section class="qflow dismissed" aria-label={t('ask.label')} data-testid="ask:dismissed">
    <header class="qf-head">
      <span class="qf-badge"><Icon name="ban" size={14} />{t('ask.dismissed')}</span>
    </header>
    <ol class="qf-recap">
      {#each block.questions as q, index (q.id)}
        <li><span class="qf-recap-head">{headerOf(q, index)}</span><span class="qf-recap-q">{q.question}</span></li>
      {/each}
    </ol>
  </section>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <section class="qflow" bind:this={root} aria-label={t('ask.label')} data-testid="ask:flow"
    data-step={onSummary ? 'summary' : current.id} aria-busy={sending} onkeydown={keydown}>
    <header class="qf-head">
      <span class="qf-badge">
        <Icon name={onSummary ? 'listChecks' : 'question'} size={14} />
        <span data-testid="ask:header">{onSummary ? t('ask.summary') : headerOf(current, step)}</span>
      </span>
      <span class="qf-count" aria-live="polite" data-testid="ask:count">
        {onSummary ? t('ask.summary') : t('ask.progress', { n: step + 1, total })}
      </span>
    </header>

    {#if total > 1}
      <div class="qf-progress" role="group" aria-label={t('ask.label')}>
        {#each block.questions as q, index (q.id)}
          <button type="button" class="qf-seg" data-testid="ask:seg"
            data-state={index === step ? 'current' : isAnswered(picks[q.id]) ? 'done' : 'todo'}
            aria-label={t('ask.go', { n: index + 1 })} aria-current={index === step ? 'step' : undefined}
            disabled={!live || index > firstOpen} onclick={() => go(index)}></button>
        {/each}
      </div>
    {/if}

    {#key step}
      <div class="qf-step" in:enter>
        {#if onSummary}
          <h3 class="qf-title" tabindex="-1">{t('ask.summary')}</h3>
          <p class="qf-desc">{t('ask.summaryHint')}</p>
          <ol class="qf-review" data-testid="ask:summary">
            {#each block.questions as q, index (q.id)}
              <li>
                <button type="button" class="qf-review-row" disabled={!live} onclick={() => go(index)}
                  aria-label={`${t('ask.edit')}: ${q.question}`}>
                  <span class="qf-review-n">{index + 1}</span>
                  <span class="qf-review-text">
                    <span class="qf-recap-q">{q.question}</span>
                    <span class="qf-recap-a">{answerOf(q)}</span>
                  </span>
                  <span class="qf-review-edit"><Icon name="edit" size={14} /></span>
                </button>
              </li>
            {/each}
          </ol>
        {:else}
          {@const q = current}
          <h3 class="qf-title" id={`${uid}-${q.id}`} tabindex="-1">{q.question}</h3>
          {#if q.description}<p class="qf-desc">{q.description}</p>{/if}
          <p class="qf-mode">{q.multiple ? t('ask.multiple') : t('ask.single')}</p>
          <div class="qf-options" role={q.multiple ? 'group' : 'radiogroup'} aria-labelledby={`${uid}-${q.id}`}>
            {#each q.options as option, index (option.id)}
              {@const checked = currentPick.ids.includes(option.id)}
              <label class="qf-opt" class:checked class:free={option.free} data-testid="ask:option">
                <input class="sr-only" type={q.multiple ? 'checkbox' : 'radio'} name={`${uid}-${q.id}`}
                  value={option.id} {checked} disabled={!live}
                  onchange={(event) => { toggle(q, option.id, event.currentTarget.checked); if (option.free && event.currentTarget.checked) void focusOther(); }} />
                <span class="qf-mark" class:box={q.multiple} aria-hidden="true">
                  {#if q.multiple}<Icon name="check" size={12} />{/if}
                </span>
                <span class="qf-opt-text">
                  <span class="qf-opt-label">{option.free ? t('ask.other') : option.label}</span>
                  {#if option.free}
                    <span class="qf-opt-desc">{t('ask.otherHint')}</span>
                  {:else if option.description}
                    <span class="qf-opt-desc">{option.description}</span>
                  {/if}
                </span>
                {#if index < 9}<kbd class="qf-key" aria-hidden="true">{index + 1}</kbd>{/if}
              </label>
              {#if option.free}
                <textarea class="qf-other-field" class:on={checked} rows="1" data-testid="ask:other"
                  aria-label={t('ask.other')} placeholder={t('ask.otherPlaceholder')} disabled={!live}
                  value={currentPick.other} oninput={(event) => writeOther(q, event.currentTarget.value)}></textarea>
              {/if}
            {/each}
          </div>
        {/if}
      </div>
    {/key}

    {#if warned}<p class="qf-warn" role="alert">{t('ask.required')}</p>{/if}

    <footer class="qf-foot">
      <span class="qf-keys">{t('ask.keys')}</span>
      <div class="qf-nav">
        {#if step > 0}
          <button type="button" class="secondary qf-btn" data-testid="ask:back" disabled={!live} onclick={() => go(step - 1)}>
            <Icon name="back" size={16} />{t('ask.back')}
          </button>
        {/if}
        {#if onSummary}
          <button type="button" class="primary qf-btn" data-testid="ask:send" disabled={!live || firstOpen < total} onclick={submit}>
            {t('ask.send')}<Icon name="send" size={16} />
          </button>
        {:else}
          <button type="button" class="primary qf-btn" data-testid="ask:next" disabled={!live}
            class:soft={!isAnswered(currentPick)} onclick={next}>
            {step === total - 1 ? t('ask.review') : t('ask.next')}<Icon name="forward" size={16} />
          </button>
        {/if}
      </div>
    </footer>
  </section>
{/if}

<style>
  .qflow {
    --qf-tint: color-mix(in srgb, var(--aqua) 12%, var(--field));
    width: 560px; max-width: 100%; margin: 6px 0 2px; padding: 14px 14px 12px; display: grid; gap: 10px; white-space: normal;
    background: linear-gradient(180deg, color-mix(in srgb, var(--aqua) 7%, var(--field)), var(--field) 60%);
    border: 1px solid color-mix(in srgb, var(--aqua) 28%, var(--line)); border-radius: 16px;
    box-shadow: 0 8px 24px color-mix(in srgb, var(--base) 70%, transparent), inset 0 1px 0 color-mix(in srgb, var(--ink) 6%, transparent);
  }
  /* El bloque vive dentro del Markdown del chat: anula sus listas numeradas. */
  .qflow ol.qf-review, .qflow ol.qf-recap { list-style: none; margin: 0; padding: 0; }
  .qflow ol.qf-review > li { display: block; }
  .qflow ol.qf-recap > li { display: grid; }
  .qflow.done, .qflow.dismissed { gap: 8px; padding: 12px; background: var(--field); border-color: var(--line); box-shadow: none; }
  .qflow.dismissed { opacity: .7; }

  .qf-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-width: 0; }
  .qf-badge {
    display: inline-flex; align-items: center; gap: 6px; min-width: 0; padding: 3px 10px 3px 8px;
    color: var(--aqua); font-size: .74rem; font-weight: 700; letter-spacing: .04em; text-transform: uppercase;
    background: color-mix(in srgb, var(--aqua) 12%, transparent); border-radius: 999px;
  }
  .qf-badge > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .qf-badge.ok { color: var(--accent-ink); background: var(--aqua); }
  .dismissed .qf-badge { color: var(--muted); background: var(--raised); text-transform: none; letter-spacing: 0; font-weight: 600; }
  .qf-count { flex: none; color: var(--muted); font-size: .76rem; font-variant-numeric: tabular-nums; }

  .qf-progress { display: flex; gap: 4px; }
  .qf-seg {
    flex: 1; height: 5px; padding: 0; border: 0; border-radius: 99px; background: var(--raised);
    transition: background var(--motion-fast, 150ms) var(--motion-out, ease-out), transform var(--motion-fast, 150ms);
  }
  .qf-seg:disabled { opacity: 1; }
  .qf-seg[data-state='done'] { background: color-mix(in srgb, var(--aqua) 55%, var(--raised)); }
  .qf-seg[data-state='current'] { background: var(--aqua); }
  .qf-seg:not(:disabled):hover { transform: scaleY(1.6); }

  .qf-step { display: grid; gap: 8px; min-width: 0; }
  .qf-title { margin: 2px 0 0; font-size: 1.02rem; line-height: 1.3; letter-spacing: -.01em; overflow-wrap: anywhere; }
  .qf-title:focus { outline: none; }
  .qf-desc { margin: -2px 0 0; color: var(--muted); font-size: .86rem; overflow-wrap: anywhere; }
  .qf-mode { margin: 0; color: var(--muted); font-size: .72rem; letter-spacing: .03em; }

  .qf-options { display: grid; gap: 6px; }
  .qf-opt {
    position: relative; display: grid; grid-template-columns: auto 1fr auto; align-items: start; gap: 10px;
    padding: 9px 10px 9px 11px; cursor: pointer; font-size: .92rem; border: 1px solid var(--line); border-radius: 12px;
    background: color-mix(in srgb, var(--surface) 70%, transparent);
    transition: border-color var(--motion-fast, 150ms) var(--motion-out, ease-out), background var(--motion-fast, 150ms) var(--motion-out, ease-out), transform var(--motion-fast, 150ms);
  }
  .qf-opt:hover { background: var(--hover); }
  .qf-opt:active { transform: scale(.99); }
  .qf-opt.checked { border-color: var(--aqua); background: var(--qf-tint); }
  .qf-opt:has(:focus-visible) { outline: 2px solid var(--aqua); outline-offset: 2px; }
  .qf-opt:has(:disabled) { cursor: default; }
  .qf-opt-text { display: grid; gap: 1px; min-width: 0; }
  .qf-opt-label { font-weight: 600; overflow-wrap: anywhere; }
  .qf-opt-desc { color: var(--muted); font-size: .8rem; line-height: 1.35; overflow-wrap: anywhere; }
  .qf-opt.free .qf-opt-label { font-weight: 600; font-style: italic; }
  .qf-key {
    min-width: 20px; padding: 1px 5px; color: var(--muted); font: 600 .7rem/1.4 inherit; text-align: center;
    border: 1px solid var(--line); border-radius: 6px; background: var(--base);
  }
  .qf-opt.checked .qf-key { color: var(--aqua); border-color: color-mix(in srgb, var(--aqua) 45%, var(--line)); }

  .qf-mark {
    display: grid; place-items: center; width: 18px; height: 18px; margin-top: 2px; color: var(--accent-ink);
    border: 2px solid var(--outline); border-radius: 50%; background: var(--base);
    transition: border-color var(--motion-fast, 150ms), background var(--motion-fast, 150ms);
  }
  .qf-mark::after {
    content: ''; width: 8px; height: 8px; border-radius: 50%; background: var(--aqua); transform: scale(0);
    transition: transform var(--motion-base, 240ms) cubic-bezier(.34, 1.56, .64, 1);
  }
  .checked .qf-mark { border-color: var(--aqua); }
  .checked .qf-mark::after { transform: scale(1); }
  .qf-mark.box { border-radius: 5px; }
  .qf-mark.box::after { display: none; }
  .qf-mark.box :global(svg) { transform: scale(0); transition: transform var(--motion-base, 240ms) cubic-bezier(.34, 1.56, .64, 1); }
  .checked .qf-mark.box { background: var(--aqua); }
  .checked .qf-mark.box :global(svg) { transform: scale(1); }

  .qf-other-field {
    width: 100%; min-height: 38px; max-height: 8em; margin: -2px 0 0; padding: 8px 11px; resize: none; field-sizing: content;
    color: var(--ink); line-height: 1.4; border: 1px dashed var(--outline); border-radius: 10px; background: var(--base);
    transition: border-color var(--motion-fast, 150ms);
  }
  .qf-other-field.on { border-style: solid; border-color: var(--aqua); }
  .qf-other-field:focus { outline: none; border-color: var(--aqua); }
  .qf-other-field::placeholder { color: var(--muted); }

  .qf-review { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .qf-review-row {
    width: 100%; display: grid; grid-template-columns: auto 1fr auto; align-items: center; gap: 10px; padding: 8px 10px;
    text-align: left; border: 1px solid var(--line); border-radius: 12px; background: color-mix(in srgb, var(--surface) 70%, transparent);
  }
  .qf-review-row:not(:disabled):hover { background: var(--hover); border-color: var(--outline); }
  .qf-review-n {
    display: grid; place-items: center; width: 22px; height: 22px; color: var(--accent-ink); font-size: .74rem; font-weight: 700;
    background: var(--aqua); border-radius: 50%;
  }
  .qf-review-text { display: grid; gap: 1px; min-width: 0; }
  .qf-review-edit { color: var(--muted); }

  .qf-recap { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .qf-recap li { display: grid; gap: 1px; padding-left: 10px; border-left: 2px solid color-mix(in srgb, var(--aqua) 40%, var(--line)); }
  .dismissed .qf-recap li { border-left-color: var(--line); }
  .qf-recap-head { color: var(--muted); font-size: .7rem; font-weight: 700; letter-spacing: .04em; text-transform: uppercase; }
  .qf-recap-q { font-size: .86rem; overflow-wrap: anywhere; }
  .qf-recap-a { color: var(--aqua); font-size: .86rem; font-weight: 600; overflow-wrap: anywhere; }

  .qf-warn { margin: 0; color: var(--warn, #ffdc91); font-size: .8rem; }
  .qf-foot { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; padding-top: 2px; }
  .qf-keys { color: var(--muted); font-size: .7rem; opacity: .8; }
  .qf-nav { display: flex; gap: 6px; margin-left: auto; }
  .qf-btn { display: inline-flex; align-items: center; gap: 6px; padding: 7px 12px; border-radius: 10px; }
  .qf-btn.primary { padding-right: 10px; }
  .qf-btn.secondary { padding-left: 8px; }
  .qf-btn.soft { opacity: .6; }

  @media (max-width: 455px) { .qf-keys { display: none; } }
  @media (prefers-reduced-motion: reduce) {
    .qf-opt, .qf-mark, .qf-mark::after, .qf-mark.box :global(svg), .qf-seg { transition: none; }
  }
</style>

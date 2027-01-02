<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { GoalView } from '../shared/ipc.generated';
  import ChipDialog from './ChipDialog.svelte';

  /**
   * El objetivo del chat. `project` indica si es un chat de proyecto: solo ahí se puede pedir un
   * comando de comprobación. `onactive` avisa si está avanzando solo, para mover al avatar.
   */
  let { conversationId, project, onactive }: {
    conversationId: string;
    project: boolean;
    onactive: (active: boolean) => void;
  } = $props();
  const fresh = { text: '', conditions: '', command: '', checker: '', maxTurns: 10, maxMinutes: 30, maxTokens: 200_000 };
  let goal = $state<GoalView | null>(null);
  let form = $state({ ...fresh });
  let error = $state('');
  let busy = $state(false);
  const active = $derived(goal?.state === 'active');
  /** Cancelado es como no tener objetivo: el botón vuelve a su nombre. */
  const shown = $derived(goal && goal.state !== 'cancelled' ? goal : null);
  const stateName = (value: GoalView) => t(`goal.state.${value.state as 'active' | 'paused' | 'met' | 'stopped' | 'cancelled'}`);
  const within = (value: number | null, min: number, max: number) => value !== null && Number.isInteger(value) && value >= min && value <= max;
  const limitsOk = $derived(within(form.maxTurns, 1, 50) && within(form.maxMinutes, 1, 240) && within(form.maxTokens, 1000, 2_000_000));
  const ready = $derived(!!form.text.trim() && limitsOk);

  /** Trae el objetivo; el formulario solo se rellena cuando la persona no lo está editando. */
  async function load(fill = false) {
    try {
      goal = await invoke<GoalView | null>('goal_get', { conversationId });
    } catch {
      return;
    }
    if (fill && goal) {
      form = {
        text: goal.text, conditions: goal.conditions, command: goal.command, checker: goal.checker,
        maxTurns: goal.max_turns, maxMinutes: goal.max_minutes, maxTokens: goal.max_tokens,
      };
    }
  }

  $effect(() => { void load(true); });
  // El estado puede cambiar sin que llegue un mensaje (al cumplirse o desde el teléfono).
  $effect(() => {
    const timer = setInterval(() => void load(), active ? 2000 : 10_000);
    return () => clearInterval(timer);
  });
  $effect(() => {
    onactive(active);
    return () => onactive(false);
  });

  async function run(work: () => Promise<GoalView>) {
    busy = true;
    error = '';
    try {
      goal = await work();
    } catch (failure) {
      error = t(failure === 'invalid_input' ? 'goal.invalid' : 'goal.failed');
    } finally {
      busy = false;
    }
  }

  const save = () => invoke<GoalView>('goal_save', { conversationId, ...form });
  const control = (action: 'start' | 'pause' | 'cancel') =>
    invoke<GoalView>('goal_control', { conversationId, action });
  const start = () => run(async () => {
    await save();
    return control('start');
  });
</script>

<ChipDialog icon="target" label={shown ? `${t('goal.title')}: ${stateName(shown)}` : t('goal.title')} title={t('goal.title')}
  help={t('goal.about')} testid="goal" lit={active} focus="textarea:enabled">
  {#if shown && (shown.turns || shown.note)}
    <div class="progress" data-state={shown.state}>
      <strong>{stateName(shown)}</strong>
      {#if shown.turns}
        <progress max={shown.max_turns} value={shown.turns} aria-label={t('goal.turns')}></progress>
        <p data-testid="goal:used">{t('goal.used', { turns: shown.turns, maxTurns: shown.max_turns, minutes: Math.ceil(shown.seconds / 60), tokens: shown.tokens })}</p>
      {/if}
      {#if shown.note}<p class="note-text" data-testid="goal:note">{shown.note}</p>{/if}
    </div>
  {/if}
  <form novalidate onsubmit={(event) => { event.preventDefault(); if (ready) void start(); }}>
    <label>{t('goal.text')}
      <textarea rows="2" disabled={active} placeholder={t('goal.textExample')} bind:value={form.text}></textarea></label>
    <label>{t('goal.conditions')}
      <textarea rows="2" disabled={active} placeholder={t('goal.conditionsExample')} bind:value={form.conditions}></textarea></label>
    <details>
      <summary>{t('goal.more')}</summary>
      <div class="more">
        <div class="limits">
          <label>{t('goal.turns')}<input type="number" min="1" max="50" disabled={active} bind:value={form.maxTurns} /></label>
          <label>{t('goal.minutes')}<input type="number" min="1" max="240" disabled={active} bind:value={form.maxMinutes} /></label>
          <label>{t('goal.tokens')}<input type="number" min="1000" max="2000000" step="1000" disabled={active} bind:value={form.maxTokens} /></label>
        </div>
        <p class="hint">{t('goal.limitsHelp')}</p>
        {#if project || form.command}
          <label>{t('goal.command')}<input disabled={active} bind:value={form.command} /></label>
          <p class="hint">{t('goal.commandHelp')}</p>
        {/if}
        <label>{t('goal.checker')}<input disabled={active} placeholder={t('goal.checkerExample')} bind:value={form.checker} /></label>
      </div>
    </details>
    {#if error || !limitsOk}<p class="error" role="alert">{error || t('goal.invalid')}</p>{/if}
    <div class="buttons">
      {#if shown}
        <button type="button" class="secondary" disabled={busy} onclick={() => run(() => control('cancel'))}>{t('goal.cancel')}</button>
      {/if}
      {#if active}
        <button type="button" class="primary" disabled={busy} onclick={() => run(() => control('pause'))}>{t('goal.pause')}</button>
      {:else}
        <button type="button" class="secondary" disabled={busy || !ready} onclick={() => run(save)}>{t('goal.save')}</button>
        <button type="submit" class="primary" disabled={busy || !ready}>{t(goal?.state === 'paused' && goal.turns ? 'goal.resume' : 'goal.start')}</button>
      {/if}
    </div>
  </form>
</ChipDialog>

<style>
  form, label, .more { display: flex; flex-direction: column; }
  form { gap: 12px; }
  label { gap: 4px; }
  .more { gap: 10px; margin-top: 10px; }
  textarea, input {
    width: 100%; min-width: 0; padding: 8px 10px; font: inherit; color: var(--ink); background: var(--field);
    border: 1px solid var(--outline); border-radius: 8px; resize: none;
  }
  textarea { field-sizing: content; min-height: 3.6em; max-height: 10em; }
  textarea::placeholder, input::placeholder { color: var(--muted); }
  textarea:focus-visible, input:focus-visible { outline: 0; border-color: var(--aqua); }
  textarea:disabled, input:disabled { opacity: .7; }
  summary { width: fit-content; font-size: .86rem; color: var(--muted); cursor: pointer; }
  p { margin: 0; }
  .hint { font-size: .8rem; color: var(--muted); }
  .limits { display: grid; grid-template-columns: repeat(auto-fit, minmax(90px, 1fr)); gap: 10px; }
  .buttons { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 4px; }
  .progress { display: grid; gap: 4px; margin-bottom: 14px; padding: 10px 12px; font-size: .84rem; background: var(--field); border: 1px solid var(--line); border-radius: 8px; }
  .progress[data-state='active'] strong, .progress[data-state='met'] strong { color: var(--aqua); }
  progress { width: 100%; height: 6px; accent-color: var(--aqua); }
  .note-text { white-space: pre-wrap; }
  .error { font-size: .84rem; color: #ffdc91; }
</style>

<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { GoalView } from '../shared/ipc.generated';

  let { conversationId, onactive }: { conversationId: string; onactive: (active: boolean) => void } = $props();
  const fresh = { text: '', conditions: '', command: '', checker: '', maxTurns: 10, maxMinutes: 30, maxTokens: 200_000 };
  let goal = $state<GoalView | null>(null);
  let form = $state({ ...fresh });
  let error = $state('');
  let busy = $state(false);
  const active = $derived(goal?.state === 'active');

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

<details data-testid="goal">
  <summary>{t('goal.title')}{#if goal}: {t(`goal.state.${goal.state as 'active' | 'paused' | 'met' | 'stopped' | 'cancelled'}`)}{/if}</summary>
  {#if goal && goal.turns}
    <p data-testid="goal:used">{t('goal.used', { turns: goal.turns, maxTurns: goal.max_turns, minutes: Math.ceil(goal.seconds / 60), tokens: goal.tokens })}</p>
  {/if}
  {#if goal?.note}<p class="note" data-testid="goal:note">{goal.note}</p>{/if}
  <form onsubmit={(event) => { event.preventDefault(); void start(); }}>
    <label>{t('goal.text')}<textarea rows="2" required disabled={active} bind:value={form.text}></textarea></label>
    <label>{t('goal.conditions')}<textarea rows="2" disabled={active} bind:value={form.conditions}></textarea></label>
    <label>{t('goal.command')}<input disabled={active} bind:value={form.command} /></label>
    <label>{t('goal.checker')}<input disabled={active} bind:value={form.checker} /></label>
    <div class="limits">
      <label>{t('goal.turns')}<input type="number" min="1" max="50" disabled={active} bind:value={form.maxTurns} /></label>
      <label>{t('goal.minutes')}<input type="number" min="1" max="240" disabled={active} bind:value={form.maxMinutes} /></label>
      <label>{t('goal.tokens')}<input type="number" min="1000" max="2000000" step="1000" disabled={active} bind:value={form.maxTokens} /></label>
    </div>
    <p>{t('goal.note')}</p>
    <div class="buttons">
      {#if active}
        <button type="button" disabled={busy} onclick={() => run(() => control('pause'))}>{t('goal.pause')}</button>
      {:else}
        <button type="submit" disabled={busy}>{t(goal?.state === 'paused' && goal.turns ? 'goal.resume' : 'goal.start')}</button>
        <button type="button" class="secondary" disabled={busy || !form.text.trim()} onclick={() => run(save)}>{t('goal.save')}</button>
      {/if}
      {#if goal && goal.state !== 'cancelled'}
        <button type="button" class="secondary" disabled={busy} onclick={() => run(() => control('cancel'))}>{t('goal.cancel')}</button>
      {/if}
    </div>
    {#if error}<p role="alert">{error}</p>{/if}
  </form>
</details>

<style>
  details { padding: 0 .75rem; flex: none; max-block-size: 18rem; overflow: auto; }
  summary { cursor: pointer; }
  form, label { display: flex; flex-direction: column; gap: .25rem; }
  form { gap: .5rem; padding-block: .4rem; }
  p { margin: .2rem 0; }
  .note { white-space: pre-wrap; overflow-wrap: anywhere; }
  .limits, .buttons { display: flex; flex-wrap: wrap; gap: .5rem; }
  .limits input { inline-size: 7rem; }
</style>

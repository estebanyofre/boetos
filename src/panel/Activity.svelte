<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import Reminders from './Reminders.svelte';
  import { locale, lookup, t } from '../shared/i18n.svelte';
  import type { ProfilesView, RunStepView, RunView } from '../shared/ipc.generated';
  import { act, clock, orchestra, runSteps, startOrchestra, tokens } from './orchestra.svelte';

  let open = $state<string>();
  let steps = $state<RunStepView[]>([]);
  let goal = $state('');
  let agentId = $state('');

  const runs = $derived(orchestra.view?.runs ?? []);
  const live = $derived(runs.filter((run) => run.state === 'queued' || run.state === 'running'));
  const recent = $derived(runs.filter((run) => run.state !== 'queued' && run.state !== 'running'));
  const agents = $derived(orchestra.view?.agents ?? []);

  let profiles = $state<ProfilesView['profiles']>([]);
  /** Nombre del perfil con el que corrió; su id si ya se borró. */
  const profileName = (id: string) => profiles.find((profile) => profile.id === id)?.name ?? id;

  onMount(() => {
    startOrchestra();
    invoke<ProfilesView>('list_profiles').then((view) => { profiles = view.profiles; }).catch(() => {});
  });

  // El agente principal viene preseleccionado en cuanto se conoce la lista.
  $effect(() => { if (!agentId && agents.length) agentId = agents[0].id; });

  // Mientras se mira el detalle de una ejecución, su registro sigue el avance de la foto.
  $effect(() => {
    const current = open && runs.find((run) => run.id === open);
    if (current) void runSteps(current.id).then((list) => { if (open === current.id) steps = list; });
    else steps = [];
  });

  const icon = (run: RunView) => run.state === 'completed' ? 'check' : run.state === 'failed' ? 'ban'
    : run.state === 'cancelled' ? 'close' : run.state === 'running' ? 'refresh' : 'history';

  async function launch() {
    if (!goal.trim()) return;
    const target = agentId || agents[0]?.id;
    if (target && await act({ action: 'start_run', agent_id: target, goal })) goal = '';
  }
</script>

<section class="activity" aria-label={t('panel.activity')}>
  <form class="launch" onsubmit={(event) => { event.preventDefault(); void launch(); }}>
    <select aria-label={t('activity.agent')} bind:value={agentId} data-testid="activity-agent">
      {#each agents as agent (agent.id)}<option value={agent.id}>{agent.name}</option>{/each}
    </select>
    <input aria-label={t('activity.goal')} placeholder={t('activity.goal')} maxlength="8000" bind:value={goal} data-testid="activity-goal" />
    <Btn icon="send" label={t('activity.start')} variant="solid" data-testid="activity-start"
      disabled={!goal.trim() || !agents.length} />
  </form>
  {#if orchestra.error}<p role="alert">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

  <Reminders />

  {#each [{ key: 'live', list: live, title: t('activity.live') }, { key: 'recent', list: recent, title: t('activity.recent') }] as group (group.key)}
    <h2>{group.title} <small>{group.list.length}</small></h2>
    {#if group.list.length}
      <ul class="runs" data-testid={`activity-${group.key}`}>
        {#each group.list as run (run.id)}
          <li data-state={run.state}>
            <button class="line" aria-expanded={open === run.id} onclick={() => open = open === run.id ? undefined : run.id}>
              <span class="state" title={lookup(`run.${run.state}`, {}, run.state)}><Icon name={icon(run)} size={16} /></span>
              <span class="who">{run.agent_name}</span>
              <span class="goal">{run.goal}</span>
              <span class="meta">{lookup(`run.source.${run.source}`, {}, run.source)} · {clock(run.started_at ?? run.created_at)} · <span title={t('activity.steps')}>{run.steps}</span>{#if tokens(run)}{' · '}<span data-testid="run-tokens">{tokens(run)}</span>{/if}</span>
            </button>
            {#if run.state === 'queued' || run.state === 'running'}
              <Btn icon="stop" label={t('activity.cancel')} variant="outline" data-testid="activity-cancel" onclick={() => act({ action: 'cancel_run', id: run.id })} />
            {/if}
            {#if open === run.id}
              <div class="detail">
                <p class="full">{run.goal}</p>
                {#if run.profile_id && run.reasoning}
                  <p class="usage" data-testid="run-profile">{t('activity.profile', {
                    profile: profileName(run.profile_id), level: lookup(`profiles.${run.reasoning}`, {}, run.reasoning),
                  })}</p>
                {/if}
                {#if tokens(run)}
                  <p class="usage" data-testid="run-usage">{t('activity.usage', {
                    model: run.model ?? '', input: run.input_tokens.toLocaleString(locale.lang), output: run.output_tokens.toLocaleString(locale.lang),
                  })}{#if run.tokens_estimated} {t('activity.estimated')}{/if}</p>
                {/if}
                <ol>
                  {#each steps as step (step.ordinal)}
                    <li data-kind={step.kind}><b>{lookup(`step.${step.kind}`, {}, step.kind)}</b> <span>{step.text}</span></li>
                  {/each}
                </ol>
                {#if run.result}<p class="result"><b>{t('activity.result')}</b> {run.result}</p>{/if}
                {#if run.error}<p class="fail"><b>{t('activity.error')}</b> {lookup(`error.${run.error}`, {}, run.error)}</p>{/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="empty">{t('activity.empty')}</p>
    {/if}
  {/each}
</section>

<style>
  .activity { padding: 16px 22px 24px; display: grid; gap: 10px; align-content: start; overflow-y: auto; flex: 1; min-height: 0; scrollbar-width: none; }
  .activity::-webkit-scrollbar { display: none; }
  .launch { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .launch input { flex: 1 1 200px; width: auto; }
  .launch select { width: auto; flex: 0 1 170px; }
  select, input { padding: 8px; font: inherit; font-size: .92rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; min-width: 0; }
  h2 { margin: 8px 0 0; font-size: .8rem; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); }
  h2 small { font-size: .78rem; opacity: .7; }
  .runs { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .runs > li { display: grid; grid-template-columns: 1fr auto; align-items: center; gap: 4px 8px; background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 4px 6px 4px 4px; }
  .line { display: grid; grid-template-columns: 24px auto 1fr auto; gap: 8px; align-items: center; text-align: left; background: none; border: 0; color: inherit; font: inherit; padding: 6px; cursor: pointer; min-width: 0; border-radius: 8px; }
  .line:hover { background: var(--active); }
  .state { display: grid; place-items: center; color: var(--muted); }
  [data-state='running'] .state { color: var(--aqua); }
  [data-state='running'] .state :global(svg) { animation: spin 1.6s linear infinite; }
  [data-state='completed'] .state { color: #8be0a8; }
  [data-state='failed'] .state { color: #ffbbaa; }
  .who { font-weight: 600; font-size: .88rem; white-space: nowrap; }
  .goal { color: var(--muted); font-size: .86rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .meta { color: var(--muted); font-size: .74rem; white-space: nowrap; }
  .detail { grid-column: 1 / -1; display: grid; gap: 6px; padding: 4px 8px 8px; font-size: .84rem; }
  .detail p { margin: 0; overflow-wrap: anywhere; white-space: pre-wrap; }
  .full, .usage { color: var(--muted); }
  .usage { font-size: .78rem; }
  ol { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; max-height: 34vh; overflow: auto; }
  ol li { display: grid; grid-template-columns: 64px 1fr; gap: 8px; font: .8rem/1.45 Consolas, monospace; border-left: 2px solid var(--line); padding-left: 8px; }
  ol li b { color: var(--muted); font-weight: 600; }
  ol li span { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 9em; overflow: auto; }
  ol li[data-kind='action'] { border-left-color: var(--aqua); }
  ol li[data-kind='result'] { border-left-color: #8be0a8; }
  .fail { color: #ffbbaa; }
  .empty { margin: 0; color: var(--muted); font-size: .86rem; }
  [role=alert] { color: #ffbbaa; margin: 0; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { [data-state='running'] .state :global(svg) { animation: none; } }
</style>

<script lang="ts">
  import { onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { RunStepView, RunView } from '../shared/ipc.generated';
  import { act, clock, orchestra, runSteps, startOrchestra } from './orchestra.svelte';

  let open = $state<string>();
  let steps = $state<RunStepView[]>([]);
  let goal = $state('');
  let agentId = $state('');
  let mode = $state<'agent' | 'cli'>('agent');
  let projectId = $state('');
  let tool = $state('claude');
  let openJob = $state<string>();

  const runs = $derived(orchestra.view?.runs ?? []);
  const live = $derived(runs.filter((run) => run.state === 'queued' || run.state === 'running'));
  const recent = $derived(runs.filter((run) => run.state !== 'queued' && run.state !== 'running'));
  const agents = $derived(orchestra.view?.agents ?? []);
  const projects = $derived(orchestra.view?.projects ?? []);
  const jobs = $derived(orchestra.view?.cli_jobs ?? []);
  const liveJobs = $derived(jobs.filter((job) => !['completed', 'failed', 'cancelled'].includes(job.state)));
  const pastJobs = $derived(jobs.filter((job) => ['completed', 'failed', 'cancelled'].includes(job.state)));

  onMount(startOrchestra);

  // El agente principal viene preseleccionado en cuanto se conoce la lista.
  $effect(() => { if (!agentId && agents.length) agentId = agents[0].id; });
  $effect(() => { if (!projectId && projects.length) projectId = projects[0].id; });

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
    if (mode === 'cli') {
      const project = projectId || projects[0]?.id;
      if (project && await act({ action: 'start_cli', project_id: project, tool, prompt: goal })) goal = '';
      return;
    }
    const target = agentId || agents[0]?.id;
    if (target && await act({ action: 'start_run', agent_id: target, goal })) goal = '';
  }
</script>

<section class="activity" aria-label={t('panel.activity')}>
  <form class="launch" onsubmit={(event) => { event.preventDefault(); void launch(); }}>
    <div class="modes" role="group" aria-label={t('activity.mode')}>
      <button type="button" class="icon-btn" aria-pressed={mode === 'agent'} title={t('activity.modeAgent')} aria-label={t('activity.modeAgent')}
        data-testid="activity-mode-agent" onclick={() => mode = 'agent'}><Icon name="bot" size={18} /></button>
      <button type="button" class="icon-btn" aria-pressed={mode === 'cli'} title={t('activity.modeCli')} aria-label={t('activity.modeCli')}
        data-testid="activity-mode-cli" onclick={() => mode = 'cli'}><Icon name="terminal" size={18} /></button>
    </div>
    {#if mode === 'agent'}
      <select aria-label={t('activity.agent')} bind:value={agentId} data-testid="activity-agent">
        {#each agents as agent (agent.id)}<option value={agent.id}>{agent.name}</option>{/each}
      </select>
    {:else}
      <select aria-label={t('activity.project')} bind:value={projectId} data-testid="activity-project">
        {#each projects as project (project.id)}<option value={project.id}>{project.name}</option>{/each}
      </select>
      <select aria-label={t('activity.tool')} bind:value={tool} data-testid="activity-tool">
        <option value="claude">Claude Code</option><option value="codex">Codex</option><option value="opencode">OpenCode</option>
      </select>
    {/if}
    <input aria-label={t('activity.goal')} placeholder={mode === 'agent' ? t('activity.goal') : t('activity.cliGoal')} maxlength="8000" bind:value={goal} data-testid="activity-goal" />
    <Btn icon="send" label={t('activity.start')} variant="solid" data-testid="activity-start"
      disabled={!goal.trim() || (mode === 'agent' ? !agents.length : !projects.length)} />
  </form>
  {#if orchestra.error}<p role="alert">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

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
              <span class="meta">{lookup(`run.source.${run.source}`, {}, run.source)} · {clock(run.started_at ?? run.created_at)} · {run.steps}</span>
            </button>
            {#if run.state === 'queued' || run.state === 'running'}
              <Btn icon="stop" label={t('activity.cancel')} variant="outline" data-testid="activity-cancel" onclick={() => act({ action: 'cancel_run', id: run.id })} />
            {/if}
            {#if open === run.id}
              <div class="detail">
                <p class="full">{run.goal}</p>
                <ol>
                  {#each steps as step (step.ordinal)}
                    <li data-kind={step.kind}><b>{lookup(`step.${step.kind}`, {}, step.kind)}</b> <span>{step.text}</span></li>
                  {/each}
                </ol>
                {#if run.result}<p class="result"><b>{t('activity.result')}</b> {run.result}</p>{/if}
                {#if run.error}<p class="fail"><b>{t('activity.error')}</b> {run.error}</p>{/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="empty">{t('activity.empty')}</p>
    {/if}
  {/each}
  {#each [{ key: 'cli-live', list: liveJobs, title: t('activity.cliLive') }, { key: 'cli-past', list: pastJobs, title: t('activity.cliPast') }] as group (group.key)}
    {#if group.list.length || group.key === 'cli-live' && projects.length}
      <h2>{group.title} <small>{group.list.length}</small></h2>
      <ul class="runs" data-testid={`activity-${group.key}`}>
        {#each group.list as job (job.id)}
          <li data-state={job.state} data-stalled={job.stalled}>
            <button class="line" aria-expanded={openJob === job.id} onclick={() => openJob = openJob === job.id ? undefined : job.id}>
              <span class="state" title={lookup(`cli.${job.state}`, {}, job.state)}><Icon name={job.state === 'completed' ? 'check' : job.state === 'failed' ? 'ban' : job.state === 'running' ? 'terminal' : 'history'} size={16} /></span>
              <span class="who">{job.tool}</span>
              <span class="goal">{job.project_name} · {job.prompt}</span>
              <span class="meta">{#if job.stalled}{t('activity.stalled')}{' · '}{/if}{lookup(`cli.${job.state}`, {}, job.state)}</span>
            </button>
            {#if job.state === 'pending'}
              <div class="pair">
                <Btn icon="check" label={t('triggers.approve')} variant="solid" data-testid="cli-approve" onclick={() => act({ action: 'approve_cli', id: job.id })} />
                <Btn icon="close" label={t('activity.reject')} variant="outline" data-testid="cli-reject" onclick={() => act({ action: 'cancel_cli', id: job.id })} />
              </div>
            {:else if job.state === 'queued' || job.state === 'running'}
              <Btn icon="stop" label={t('activity.cancel')} variant="outline" data-testid="cli-cancel" onclick={() => act({ action: 'cancel_cli', id: job.id })} />
            {/if}
            {#if job.state === 'pending'}<p class="pending-note" data-testid="cli-pending">{t('activity.cliPending')}</p>{/if}
            {#if openJob === job.id}
              <div class="detail">
                <p class="full">{job.prompt}</p>
                {#if job.output}<pre class="out" data-testid="cli-output">{job.output}</pre>{:else}<p class="empty">{t('activity.noOutput')}</p>{/if}
                {#if job.exit_code !== null && job.exit_code !== undefined}<p class={job.exit_code === 0 ? 'result' : 'fail'}>{t('activity.exit', { code: job.exit_code })}</p>{/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
      {#if !group.list.length}<p class="empty">{t('activity.empty')}</p>{/if}
    {/if}
  {/each}
</section>

<style>
  .activity { padding: 16px 22px 24px; display: grid; gap: 10px; align-content: start; overflow-y: auto; flex: 1; min-height: 0; scrollbar-width: none; }
  .activity::-webkit-scrollbar { display: none; }
  .launch { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .launch input { flex: 1 1 200px; width: auto; }
  .launch select { width: auto; flex: 0 1 170px; }
  .modes { display: flex; gap: 2px; }
  .pair { display: flex; gap: 6px; }
  .pending-note { grid-column: 1 / -1; margin: 0 8px 4px; color: #ffd58a; font-size: .8rem; }
  [data-stalled='true'] { border-color: #b98a3c; }
  .out { margin: 0; font: .78rem/1.45 Consolas, monospace; white-space: pre-wrap; overflow-wrap: anywhere; max-height: 30vh; overflow: auto; background: var(--base); border-left: 2px solid var(--line); padding: 8px; }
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
  .full { color: var(--muted); }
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

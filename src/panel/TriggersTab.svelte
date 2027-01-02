<script lang="ts">
  import { confirmAction } from './confirm.svelte';
  import { onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import ScheduleMiss from '../shared/ScheduleMiss.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { ApprovalLevel, TriggerInput, TriggerView } from '../shared/ipc.generated';
  import ApprovalSelect from './ApprovalSelect.svelte';
  import CronEditor from './CronEditor.svelte';
  import { act, clock, orchestra, startOrchestra } from './orchestra.svelte';

  /** Eventos que el host sabe emitir; coincide con `HOOK_EVENTS`. */
  const EVENTS = ['app_started', 'run_completed', 'run_failed', 'conversation_message'];

  let adding = $state(false);
  let kind = $state<'schedule' | 'hook'>('schedule');
  let name = $state('');
  let prompt = $state('');
  let cron = $state('0 9 * * *');
  let cronOk = $state(false);
  let event = $state(EVENTS[2]);
  let agentId = $state('');
  let busy = $state(false);
  /** Nivel elegido en el formulario; sin elegir, el de los chats nuevos. */
  let picked = $state<ApprovalLevel>();
  const level = $derived(picked ?? orchestra.view?.default_approval ?? 'semi_automatic');

  const triggers = $derived(orchestra.view?.triggers ?? []);
  const agents = $derived(orchestra.view?.agents ?? []);

  onMount(startOrchestra);

  const when = (trigger: TriggerView) => trigger.kind === 'schedule'
    ? t('triggers.cron', { cron: trigger.cron ?? '' })
    : t('triggers.on', { event: lookup(`event.${trigger.event}`, {}, trigger.event ?? "") });

  async function create() {
    const input: TriggerInput = {
      kind, name, prompt, agent_id: agentId || null,
      cron: kind === 'schedule' ? cron.trim() : null,
      event: kind === 'hook' ? event : null,
      approval: level,
    };
    busy = true;
    if (await act({ action: 'create_trigger', trigger: input })) { adding = false; name = prompt = ''; picked = undefined; }
    busy = false;
  }
</script>

<section class="triggers" aria-label={t('tab.triggers')}>
  <p class="help">{t('triggers.lead')}</p>
  {#if orchestra.error}<p role="alert" data-testid="trigger-error">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

  {#if triggers.length}
    <ul class="list" data-testid="trigger-list">
      {#each triggers as trigger (trigger.id)}
        <li data-approved={trigger.approved} data-enabled={trigger.enabled}>
          <div class="head">
            <Icon name={trigger.kind === 'schedule' ? 'clock' : 'bolt'} size={18} />
            <strong>{trigger.name}</strong>
            <span class="grow"></span>
            {#if !trigger.approved}
              <Btn icon="check" label={t('triggers.approve')} variant="solid" data-testid="trigger-approve" onclick={() => act({ action: 'set_trigger', id: trigger.id, enabled: true, approve: true })} />
            {:else}
              <Btn icon={trigger.enabled ? 'pause' : 'play'} label={t(trigger.enabled ? 'triggers.pause' : 'triggers.resume')} variant="outline" data-testid="trigger-toggle"
                onclick={() => act({ action: 'set_trigger', id: trigger.id, enabled: !trigger.enabled, approve: false })} />
            {/if}
            <Btn icon="trash" label={t('profiles.delete')} variant="danger" data-testid="trigger-delete" onclick={async () => { if (await confirmAction(t('triggers.deleteAsk'))) await act({ action: 'delete_trigger', id: trigger.id }); }} />
          </div>
          <p class="meta">{when(trigger)} · {trigger.agent_name}
            {#if trigger.next_run_at && trigger.enabled && trigger.approved} · {t('triggers.next', { at: clock(trigger.next_run_at) })}{/if}</p>
          {#if trigger.last_skip_at != null}
            <p class="meta"><ScheduleMiss at={trigger.last_skip_at} reason={trigger.last_skip_reason} /></p>
          {/if}
          {#if !trigger.approved}<p class="pending" data-testid="trigger-pending">{t('triggers.pending')}</p>{/if}
          <p class="prompt">{trigger.prompt}</p>
          <ApprovalSelect value={trigger.approval} hint testid="trigger-approval"
            onchange={(next) => void act({ action: 'set_trigger_approval', id: trigger.id, level: next })} />
        </li>
      {/each}
    </ul>
  {:else if !adding}
    <p class="help" data-testid="trigger-empty">{t('triggers.empty')}</p>
  {/if}

  {#if !adding}<div><Btn icon="plus" label={t('triggers.new')} variant="solid" data-testid="trigger-new" onclick={() => adding = true} /></div>{/if}

  {#if adding}
    <form onsubmit={(e) => { e.preventDefault(); void create(); }} data-testid="trigger-form">
      <div class="kinds" role="radiogroup" aria-label={t('triggers.kind')}>
        <label><input type="radio" bind:group={kind} value="schedule" /> {t('triggers.schedule')}</label>
        <label><input type="radio" bind:group={kind} value="hook" /> {t('triggers.hook')}</label>
      </div>
      <label>{t('profiles.name')}<input required maxlength="80" bind:value={name} data-testid="trigger-name" /></label>
      {#if kind === 'schedule'}
        <CronEditor bind:value={cron} bind:ok={cronOk} />
      {:else}
        <label>{t('triggers.event')}
          <select bind:value={event} data-testid="trigger-event">
            {#each EVENTS as item (item)}<option value={item}>{lookup(`event.${item}`, {}, item)}</option>{/each}
          </select>
        </label>
      {/if}
      <label>{t('triggers.agent')}
        <select bind:value={agentId} data-testid="trigger-agent">
          <option value="">{t('triggers.mainAgent')}</option>
          {#each agents.filter((a) => a.role !== 'main') as agent (agent.id)}<option value={agent.id}>{agent.name}</option>{/each}
        </select>
      </label>
      <label>{t('triggers.prompt')}<textarea required rows="5" maxlength="8000" bind:value={prompt} data-testid="trigger-prompt"></textarea></label>
      <ApprovalSelect value={level} hint testid="trigger-approval-new" onchange={(next) => picked = next} />
      <p class="help">{t('approval.unattended')}</p>
      <div class="row">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy || !name.trim() || !prompt.trim() || (kind === 'schedule' && !cronOk)} data-testid="trigger-save" />
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => adding = false} />
      </div>
    </form>
  {/if}
</section>

<style>
  .triggers { display: grid; gap: 12px; max-width: 640px; }
  .help { margin: 0; color: var(--muted); font-size: .86rem; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 8px 10px; display: grid; gap: 4px; }
  .list li[data-approved='false'] { border-color: #b98a3c; }
  .list li[data-enabled='false'] strong { opacity: .6; }
  .head { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .meta, .prompt { margin: 0; font-size: .82rem; color: var(--muted); }
  .prompt { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 5.5em; overflow: hidden; }
  .pending { margin: 0; font-size: .82rem; color: #ffd58a; }
  form { display: grid; gap: 10px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  .kinds { display: flex; gap: 16px; }
  .kinds label { display: flex; align-items: center; gap: 6px; }
  input, textarea, select { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .kinds input { width: auto; }
  textarea { resize: vertical; }
  .row { display: flex; gap: 8px; }
  [role=alert] { color: #ffbbaa; margin: 0; }
</style>

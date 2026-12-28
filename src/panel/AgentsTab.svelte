<script lang="ts">
  import { confirmAction } from './confirm.svelte';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Btn from '../shared/Btn.svelte';
  import ApprovalSelect from './ApprovalSelect.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { AgentInput, AgentView } from '../shared/ipc.generated';
  import type { ChatModelView, ProfilesView } from '../shared/ipc.generated';
  import { savedChatModels } from './chat-models';
  import { act, orchestra, startOrchestra } from './orchestra.svelte';

  let draft = $state<AgentInput>();
  let main = $state(false);
  let busy = $state(false);

  const agents = $derived(orchestra.view?.agents ?? []);
  const grants = $derived(orchestra.view?.grants ?? []);

  /** Modelos del proveedor del chat; vacío si no hay proveedor o no respondió. */
  let models = $state<ChatModelView[]>([]);

  /** Perfiles asignables: los temporales traen indicaciones propias que un agente todavía no usa. */
  let profiles = $state<ProfilesView['profiles']>([]);

  onMount(() => {
    startOrchestra();
    invoke<ProfilesView>('list_profiles')
      .then((view) => { profiles = view.profiles.filter((profile) => profile.kind !== 'temporary'); })
      .catch(() => {});
    void savedChatModels().then((list) => { models = list; });
  });

  function edit(agent: AgentView) {
    main = agent.role === 'main';
    draft = { id: agent.id, name: agent.name, system_prompt: agent.system_prompt, model: agent.model, max_steps: agent.max_steps, can_delegate: agent.can_delegate, profile_id: agent.profile_id };
  }

  function create() {
    main = false;
    draft = { id: null, name: '', system_prompt: '', model: '', max_steps: 6, can_delegate: false, profile_id: '' };
  }

  async function save() {
    if (!draft || busy) return;
    busy = true;
    if (await act({ action: 'save_agent', agent: draft })) draft = undefined;
    busy = false;
  }

  async function remove(id: string) {
    if (!(await confirmAction(t('agents.removeAsk')))) return;
    busy = true;
    if (await act({ action: 'delete_agent', id }) && draft?.id === id) draft = undefined;
    busy = false;
  }
</script>

<section class="agents" aria-label={t('tab.agents')}>
  <p class="help">{t('agents.lead')}</p>
  {#if orchestra.error}<p role="alert" data-testid="agent-error">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

  <div class="setting">
    <strong>{t('approval.default')}</strong>
    <ApprovalSelect value={orchestra.view?.default_approval ?? 'semi_automatic'} hint testid="approval-default"
      onchange={(level) => void act({ action: 'set_default_approval', level })} />
    <p class="help">{t('approval.defaultHelp')}</p>
  </div>
  {#if grants.length}
    <div class="setting">
      <strong>{t('approval.grants')}</strong>
      <ul class="grants" data-testid="approval-grants">
        {#each grants as grant (grant.key)}
          <li><span>{grant.label}</span>
            <Btn icon="trash" label={t('approval.revoke')} variant="outline" data-testid="approval-revoke"
              onclick={() => act({ action: 'revoke_action_grant', key: grant.key })} /></li>
        {/each}
      </ul>
      <p class="help">{t('approval.grantsHelp')}</p>
    </div>
  {/if}

  <ul class="list" data-testid="agent-list">
    {#each agents as agent (agent.id)}
      <li data-role={agent.role}>
        <div class="head">
          <strong>{agent.name}</strong>
          {#if agent.role === 'main'}<span class="badge">{t('agents.main')}</span>{/if}
          <span class="grow"></span>
          <Btn icon="edit" label={t('profiles.edit')} variant="outline" disabled={busy} data-testid="agent-edit" onclick={() => edit(agent)} />
          {#if agent.role !== 'main'}
            <Btn icon="trash" label={t('profiles.delete')} variant="danger" disabled={busy} data-testid="agent-delete" onclick={() => remove(agent.id)} />
          {/if}
        </div>
        <p class="line">{agent.system_prompt.split('\n')[0]}</p>
      </li>
    {/each}
  </ul>
  {#if !draft}<div><Btn icon="plus" label={t('agents.new')} variant="solid" data-testid="agent-new" onclick={create} /></div>{/if}

  {#if draft}
    <form onsubmit={(event) => { event.preventDefault(); void save(); }} data-testid="agent-form">
      <label>{t('profiles.name')}
        <input required maxlength="60" bind:value={draft.name} data-testid="agent-name" />
      </label>
      <label>{t('agents.prompt')}
        <textarea rows="9" maxlength="20000" bind:value={draft.system_prompt} data-testid="agent-prompt"></textarea>
      </label>
      {#if profiles.length || draft.profile_id}
        <label>{t('agents.profile')}
          <select bind:value={draft.profile_id} data-testid="agent-profile">
            <option value="">{t('agents.noProfile')}</option>
            {#if draft.profile_id && !profiles.some((entry) => entry.id === draft?.profile_id)}<option value={draft.profile_id}>{draft.profile_id}</option>{/if}
            {#each profiles as entry (entry.id)}<option value={entry.id}>{entry.name} · {entry.model}</option>{/each}
          </select>
        </label>
      {/if}
      <label>{t('agents.model')}
        {#if draft.profile_id}
          <span class="help">{t('agents.profileModel')}</span>
        {:else if models.length}
          <select bind:value={draft.model} data-testid="agent-model">
            <option value="">{t('agents.modelHint')}</option>
            {#if draft.model && !models.some((entry) => entry.id === draft?.model)}<option value={draft.model}>{draft.model}</option>{/if}
            {#each models as entry (entry.id)}<option value={entry.id}>{entry.display_name ?? entry.id}</option>{/each}
          </select>
        {:else}
          <input maxlength="200" bind:value={draft.model} placeholder={t('agents.modelHint')} data-testid="agent-model" />
        {/if}
      </label>
      <label>{t('agents.steps')}
        <input type="number" min="1" max="20" bind:value={draft.max_steps} data-testid="agent-steps" />
      </label>
      {#if !main}
        <label class="check"><input type="checkbox" bind:checked={draft.can_delegate} /> {t('agents.delegate')}</label>
      {/if}
      <div class="row">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy || !draft.name.trim()} data-testid="agent-save" />
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => draft = undefined} />
      </div>
    </form>
  {/if}
</section>

<style>
  .agents { display: grid; gap: 12px; max-width: 640px; }
  .help { margin: 0; color: var(--muted); font-size: .86rem; }
  .setting { display: grid; gap: 6px; font-size: .9rem; }
  .grants { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .grants li { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 4px 4px 4px 10px; background: var(--field); border: 1px solid var(--line); border-radius: 10px; overflow-wrap: anywhere; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 8px 10px; display: grid; gap: 4px; }
  .list li[data-role='main'] { border-color: #3b6c70; }
  .head { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .badge { font-size: .7rem; color: var(--accent-ink); background: var(--aqua); border-radius: 99px; padding: 1px 8px; }
  .line { margin: 0; color: var(--muted); font-size: .84rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  form { display: grid; gap: 10px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  .check { display: flex; align-items: center; gap: 8px; }
  input, textarea { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .check input { width: auto; }
  textarea { resize: vertical; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: .86rem; }
  [role=alert] { color: #ffbbaa; margin: 0; }
</style>

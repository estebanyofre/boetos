<script lang="ts">
  import { onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { AgentInput, AgentView } from '../shared/ipc.generated';
  import type { ChatModelView } from '../shared/ipc.generated';
  import { savedChatModels } from './chat-models';
  import { act, orchestra, startOrchestra } from './orchestra.svelte';

  let draft = $state<AgentInput>();
  let main = $state(false);
  let removing = $state<string>();
  let busy = $state(false);

  const agents = $derived(orchestra.view?.agents ?? []);

  /** Modelos del proveedor del chat; vacío si no hay proveedor o no respondió. */
  let models = $state<ChatModelView[]>([]);

  onMount(() => {
    startOrchestra();
    void savedChatModels().then((list) => { models = list; });
  });

  function edit(agent: AgentView) {
    main = agent.role === 'main';
    draft = { id: agent.id, name: agent.name, system_prompt: agent.system_prompt, model: agent.model, max_steps: agent.max_steps, can_delegate: agent.can_delegate };
  }

  function create() {
    main = false;
    draft = { id: null, name: '', system_prompt: '', model: '', max_steps: 6, can_delegate: false };
  }

  async function save() {
    if (!draft || busy) return;
    busy = true;
    if (await act({ action: 'save_agent', agent: draft })) draft = undefined;
    busy = false;
  }

  async function remove(id: string) {
    busy = true;
    if (await act({ action: 'delete_agent', id })) { removing = undefined; if (draft?.id === id) draft = undefined; }
    busy = false;
  }
</script>

<section class="agents" aria-label={t('tab.agents')}>
  <p class="help">{t('agents.lead')}</p>
  {#if orchestra.error}<p role="alert" data-testid="agent-error">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

  <label class="check" for="autonomy">
    <input id="autonomy" type="checkbox" data-testid="autonomy" checked={orchestra.view?.autonomous ?? true}
      disabled={busy} onchange={(event) => void act({ action: 'set_autonomy', enabled: event.currentTarget.checked })} />
    {t('agents.autonomy')}
  </label>
  <p class="help">{t('agents.autonomyHelp')}</p>

  <ul class="list" data-testid="agent-list">
    {#each agents as agent (agent.id)}
      <li data-role={agent.role}>
        <div class="head">
          <strong>{agent.name}</strong>
          {#if agent.role === 'main'}<span class="badge">{t('agents.main')}</span>{/if}
          <span class="grow"></span>
          <Btn icon="edit" label={t('profiles.edit')} variant="outline" disabled={busy} data-testid="agent-edit" onclick={() => edit(agent)} />
          {#if agent.role !== 'main'}
            <Btn icon="trash" label={t('profiles.delete')} variant="danger" disabled={busy} data-testid="agent-delete" onclick={() => removing = agent.id} />
          {/if}
        </div>
        <p class="line">{agent.system_prompt.split('\n')[0]}</p>
        {#if removing === agent.id}
          <div class="row" role="group" aria-label={t('agents.removeAsk')}>
            <span>{t('agents.removeAsk')}</span>
            <Btn icon="check" label={t('profiles.delete')} variant="danger" data-testid="agent-delete-yes" onclick={() => remove(agent.id)} />
            <Btn icon="close" label={t('profiles.cancel')} variant="outline" onclick={() => removing = undefined} />
          </div>
        {/if}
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
      <label>{t('agents.model')}
        {#if models.length}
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
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 8px 10px; display: grid; gap: 4px; }
  .list li[data-role='main'] { border-color: #3b6c70; }
  .head { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .badge { font-size: .7rem; color: #0f3440; background: var(--aqua); border-radius: 99px; padding: 1px 8px; }
  .line { margin: 0; color: var(--muted); font-size: .84rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  form { display: grid; gap: 10px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  .check { display: flex; align-items: center; gap: 8px; }
  input, textarea { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid #3a5c66; border-radius: 8px; }
  .check input { width: auto; }
  textarea { resize: vertical; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: .86rem; }
  [role=alert] { color: #ffbbaa; margin: 0; }
</style>

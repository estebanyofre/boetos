<script lang="ts">
  import { onMount } from 'svelte';
  import PathInput from './PathInput.svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import { act, orchestra, startOrchestra } from './orchestra.svelte';

  let adding = $state(false);
  let name = $state('');
  let path = $state('');
  let busy = $state(false);
  let removing = $state<string>();

  const projects = $derived(orchestra.view?.projects ?? []);

  onMount(startOrchestra);

  async function add() {
    busy = true;
    if (await act({ action: 'add_project', name, path })) { adding = false; name = path = ''; }
    busy = false;
  }

  /** Sugiere el nombre a partir de la última parte de la ruta mientras no se haya escrito uno. */
  function suggest() {
    if (!name.trim()) name = path.trim().replace(/[\\/]+$/, '').split(/[\\/]/).pop() ?? '';
  }
</script>

<section class="projects" aria-label={t('tab.projects')}>
  <p class="help">{t('projects.lead')}</p>
  {#if orchestra.error}<p role="alert" data-testid="project-error">{lookup(`orchestra.${orchestra.error}`, {}, t('profiles.error'))}</p>{/if}

  {#if projects.length}
    <ul class="list" data-testid="project-list">
      {#each projects as project (project.id)}
        <li>
          <div class="head">
            <Icon name="folder" size={18} />
            <strong>{project.name}</strong>
            <span class="grow"></span>
            <Btn icon="trash" label={t('projects.remove')} variant="danger" data-testid="project-remove" onclick={() => removing = project.id} />
          </div>
          <p class="path">{project.path}</p>
          {#if removing === project.id}
            <div class="row" role="group" aria-label={t('projects.removeAsk')}>
              <span>{t('projects.removeAsk')}</span>
              <Btn icon="check" label={t('projects.remove')} variant="danger" data-testid="project-remove-yes"
                onclick={async () => { if (await act({ action: 'remove_project', id: project.id })) removing = undefined; }} />
              <Btn icon="close" label={t('profiles.cancel')} variant="outline" onclick={() => removing = undefined} />
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if !adding}
    <p class="help" data-testid="project-empty">{t('projects.empty')}</p>
  {/if}

  {#if !adding}<div><Btn icon="plus" label={t('projects.add')} variant="solid" data-testid="project-add" onclick={() => adding = true} /></div>{/if}

  {#if adding}
    <form onsubmit={(event) => { event.preventDefault(); void add(); }} data-testid="project-form">
      <label>{t('projects.path')}
        <PathInput mode="folder" required title={t('projects.path')} placeholder="D:\proyectos\mi-app" bind:value={path} onblur={suggest} testid="project-path" />
      </label>
      <label>{t('profiles.name')}
        <input required maxlength="60" bind:value={name} data-testid="project-name" />
      </label>
      <div class="row">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy || !name.trim() || !path.trim()} data-testid="project-save" />
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => adding = false} />
      </div>
    </form>
  {/if}
</section>

<style>
  .projects { display: grid; gap: 12px; max-width: 640px; }
  .help { margin: 0; color: var(--muted); font-size: .86rem; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .list li { background: #12303a; border: 1px solid var(--line); border-radius: 10px; padding: 8px 10px; display: grid; gap: 4px; }
  .head { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .path { margin: 0; font: .8rem Consolas, monospace; color: var(--muted); overflow-wrap: anywhere; }
  form { display: grid; gap: 10px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  input { width: 100%; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid #3a5c66; border-radius: 8px; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: .86rem; }
  [role=alert] { color: #ffbbaa; margin: 0; }
</style>

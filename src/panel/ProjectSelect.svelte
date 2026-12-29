<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';

  /** El proyecto del chat: con uno elegido, el agente trabaja en su carpeta. */
  let { value, projects, onchange, testid = 'project' }: {
    value: string | null;
    projects: { id: string; name: string; path: string }[];
    onchange: (project: string | null) => void;
    testid?: string;
  } = $props();

  const current = $derived(projects.find((project) => project.id === value));
</script>

<label class="project" class:set={current} title={current?.path ?? t('conv.project.help')}>
  <Icon name="folder" size={13} />
  <span class="sr-only">{t('conv.project')}</span>
  <select value={value ?? ''} data-testid={testid} onchange={(event) => onchange(event.currentTarget.value || null)}>
    <option value="">{t('conv.project.none')}</option>
    {#each projects as project (project.id)}<option value={project.id}>{project.name}</option>{/each}
  </select>
</label>

<style>
  .project { flex: none; display: inline-flex; align-items: center; gap: 4px; max-width: 45%; padding: 2px 4px 2px 8px; font-size: .78rem; color: var(--muted); background: var(--field); border: 1px solid var(--line); border-radius: 999px; }
  .project.set, .project.set :global(svg) { color: var(--aqua); border-color: var(--aqua); }
  .project:focus-within { border-color: var(--aqua); }
  select { width: auto; min-width: 0; max-width: 100%; padding: 2px; font: inherit; color: var(--ink); background: transparent; border: 0; outline: 0; cursor: pointer; }
  option { color: var(--ink); background: var(--base); }
</style>

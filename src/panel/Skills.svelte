<script lang="ts">
  import { confirmAction } from './confirm.svelte';
  import Btn from '../shared/Btn.svelte';
  import LessonSettings from './LessonSettings.svelte';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { SkillAction, SkillView } from '../shared/ipc.generated';

  /** Tope que valida el host (`MAX_SKILL_CHARS`); aquí solo informa al escribir. */
  const MAX_CHARS = 20000;

  let { back }: { back?: () => void } = $props();
  let skills = $state<SkillView[]>([]);
  let adding = $state(false);
  let name = $state('');
  let instructions = $state('');
  let busy = $state(false);
  let error = $state('');
  let editing = $state<{ id: string; text: string } | null>(null);
  let heading: HTMLHeadingElement;

  onMount(() => {
    heading.focus();
    void manage({ action: 'list' });
  });

  /** Una operación a la vez; si el alta falla se conservan los campos escritos. */
  async function manage(request: SkillAction) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      skills = await invoke<SkillView[]>('skill_manage', { request });
      if (request.action === 'install') {
        adding = false;
        name = instructions = '';
      }
      if (request.action === 'edit') editing = null;
    } catch (failure) {
      error = lookup(`skills.${failure}`, {}, t('profiles.error'));
    } finally {
      busy = false;
    }
  }
</script>

<section class="settings skills" aria-labelledby="skills-title">
  {#if back}<button class="link" disabled={busy} onclick={back}>&lt; {t('profiles.title')}</button>{/if}
  <div class="row">
    <h1 tabindex="-1" id="skills-title" bind:this={heading}>{t('skills.title')}</h1>
    {#if !adding}
      <Btn icon="plus" label={t('skills.add')} variant="solid" disabled={busy} data-testid="skill-add" onclick={() => { adding = true; error = ''; }} />
    {/if}
  </div>
  <p>{t('skills.lead')}</p>
  <LessonSettings />
  {#if error}<p role="alert" data-testid="skill-error">{error}</p>{/if}

  {#if adding}
    <form onsubmit={(e) => { e.preventDefault(); void manage({ action: 'install', name, instructions }); }}>
      <label>{t('profiles.name')}
        <input data-testid="skill-name" required maxlength="100" bind:value={name} />
      </label>
      <label>{t('skills.instructions')}
        <textarea data-testid="skill-text" required rows="8" maxlength={MAX_CHARS} bind:value={instructions}></textarea>
      </label>
      <small>{instructions.length} / {MAX_CHARS}</small>
      <div class="row">
        <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy || !name.trim() || !instructions.trim()} data-testid="skill-save" />
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" disabled={busy} onclick={() => adding = false} />
      </div>
    </form>
  {/if}

  {#if skills.length}
    <ul class="list" data-testid="skill-list">
      {#each skills as skill (skill.id)}
        <li>
          <div class="head">
            <strong>{skill.name}</strong>
            {#if skill.origin === 'agent'}<span class="badge" data-pending={!skill.approved}>{t(skill.approved ? 'skills.byAgent' : 'skills.pending')}</span>{/if}
            {#if skill.archived}<span class="badge">{t('skills.archived')}</span>{/if}
            <span class="grow"></span>
            {#if skill.archived}<button type="button" class="link" disabled={busy} onclick={() => manage({ action: 'restore', id: skill.id })}>{t('skills.restore')}</button>{/if}
            <button type="button" class="link" disabled={busy} data-testid="skill-edit" onclick={() => (editing = { id: skill.id, text: skill.instructions })}>{t('skills.edit')}</button>
            {#if !skill.approved}<Btn icon="check" label={t('triggers.approve')} variant="solid" disabled={busy} data-testid="skill-approve" onclick={() => manage({ action: 'approve', id: skill.id })} />{/if}
            <Btn icon="trash" label={t('profiles.delete')} variant="danger" disabled={busy} data-testid="skill-remove" onclick={async () => { if (await confirmAction(t('skills.removeAsk'))) await manage({ action: 'remove', id: skill.id }); }} />
          </div>
          {#if editing?.id === skill.id}
            <form onsubmit={(e) => { e.preventDefault(); if (editing) void manage({ action: 'edit', id: skill.id, instructions: editing.text }); }}>
              <label>{t('skills.instructions')}<textarea required rows="8" maxlength={MAX_CHARS} bind:value={editing.text}></textarea></label>
              <div class="row">
                <Btn icon="save" label={t('skills.save')} variant="solid" disabled={busy || !editing.text.trim()} data-testid="skill-edit-save" />
                <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => (editing = null)} />
              </div>
            </form>
          {:else}
            <pre>{skill.instructions}</pre>
          {/if}
          {#if skill.versions.length}
            <details data-testid="skill-versions">
              <summary>{t('skills.versions')}</summary>
              {#each skill.versions as version (version.version)}
                <pre>{version.instructions}</pre>
                <button type="button" class="link" disabled={busy} onclick={() => manage({ action: 'revert', id: skill.id, version: version.version })}>{t('skills.revert')}</button>
              {/each}
            </details>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if !adding}
    <p data-testid="skill-empty">{t('skills.empty')}</p>
  {/if}
</section>

<style>
  .skills { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; align-content: start; padding: 20px 24px; width: 100%; max-width: 640px; overflow-wrap: anywhere; }
  h1 { font-size: 1.4rem; letter-spacing: -.02em; margin: 0; }
  form { display: grid; gap: 10px; }
  .row { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .row h1 { flex: 1 1 210px; }
  label { display: grid; gap: 4px; font-size: .86rem; }
  p, small { color: var(--muted); font-size: .88rem; margin: 0; }
  input, textarea { width: 100%; padding: 8px; font: inherit; font-size: 1rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  textarea { resize: vertical; }
  button { justify-self: start; }
  .link { color: var(--aqua); background: none; padding: 6px 0; border: 0; cursor: pointer; }
  .link:hover { text-decoration: underline; }
  [role=alert] { color: #ffbbaa; }
  .list { list-style: none; margin: 0; padding: 0; display: grid; gap: 12px; }
  .list li { border-top: 1px solid var(--line); padding-top: 10px; display: grid; gap: 6px; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  pre { white-space: pre-wrap; margin: 0; font: .86rem/1.5 Consolas, monospace; background: var(--base); border-left: 2px solid var(--line); padding: 10px; max-height: 22vh; overflow: auto; }
  .grow { flex: 1; }
  .badge { font-size: .7rem; border: 1px solid var(--line); border-radius: 99px; padding: 1px 8px; color: var(--muted); }
  .badge[data-pending='true'] { color: var(--accent-ink); background: #ffd58a; border-color: #ffd58a; }
</style>

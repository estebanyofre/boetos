<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import Icon from '../shared/Icon.svelte';
  import { lookup, t } from '../shared/i18n.svelte';
  import type { FileConflictMode, FileRestoreView, FileSetView } from '../shared/ipc.generated';
  import type { FilesBlock } from '../shared/proposals';

  /**
   * Los archivos que el agente cambió en una respuesta, con sus diferencias y «Deshacer». El
   * bloque guarda la lista; el estado actual y las copias se piden al host.
   */
  let { block }: { block: FilesBlock } = $props();

  let live = $state<FileSetView>();
  let gone = $state(false);
  let busy = $state(false);
  let error = $state('');
  let conflicts = $state<string[]>([]);
  let failed = $state<string[]>([]);
  let diffs = $state<Record<string, string | null>>({});

  const files = $derived(live?.files ?? block.files);
  const more = $derived(live ? 0 : block.more);
  const redo = $derived(live?.state === 'undone' || live?.state === 'redoing');
  const interrupted = $derived(live?.state === 'undoing' || live?.state === 'redoing');

  onMount(async () => {
    try { live = await invoke<FileSetView>('get_file_changes', { setId: block.id }); }
    catch (reason) { gone = reason === 'not_found'; }
  });

  async function restore(mode: FileConflictMode) {
    if (busy) return;
    busy = true;
    error = '';
    failed = [];
    try {
      const done = await invoke<FileRestoreView>('restore_file_changes', { setId: block.id, redo, mode });
      live = done.set;
      failed = done.failed;
      conflicts = mode === 'ask' ? done.conflicts : [];
    } catch (reason) {
      gone = reason === 'not_found';
      error = lookup(`files.error.${String(reason)}`) ?? t('error.unknown');
    } finally {
      busy = false;
    }
  }

  async function toggle(path: string) {
    if (path in diffs) {
      delete diffs[path];
      return;
    }
    try { diffs[path] = await invoke<string | null>('get_file_change_diff', { setId: block.id, path }); }
    catch { diffs[path] = null; }
  }
</script>

<div class="files" data-testid="files" role="group" aria-label={t('files.title')}>
  <p class="head"><Icon name="check" size={14} /><strong>{t('files.title')}</strong>
    {#if live?.state === 'undone'}<span class="muted" data-testid="files:undone">{t('proposal.undone')}</span>{/if}
  </p>
  <ul>
    {#each files as file (file.path)}
      <li>
        <button type="button" class="path" disabled={gone || file.folder} aria-expanded={file.path in diffs}
          onclick={() => toggle(file.path)}>{file.path}{file.folder ? '/' : ''}</button>
        <span class="muted">{t(`files.${file.change}`)}{file.unsaved ? ` · ${t('files.unsaved')}` : ''}</span>
        {#if file.path in diffs}
          {#if diffs[file.path] === null}<p class="muted">{t('files.noDiff')}</p>
          {:else}
            <pre data-testid="files:diff">{#each (diffs[file.path] ?? '').split('\n') as line, i (i)}<span
              class:add={line.startsWith('+')} class:remove={line.startsWith('-')}>{line}{'\n'}</span>{/each}</pre>
          {/if}
        {/if}
      </li>
    {/each}
  </ul>
  {#if more > 0}<p class="muted">{t('files.more', { n: more })}</p>{/if}
  {#if block.command}<p class="muted">{t('files.command')}</p>{/if}
  {#if interrupted}<p role="alert">{t('files.interrupted')}</p>{/if}
  {#if failed.length}<p role="alert">{t('files.failed', { paths: failed.join(', ') })}</p>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
  {#if gone}
    <p class="muted" data-testid="files:gone">{t('files.gone')}</p>
  {:else if conflicts.length}
    <div role="alert" data-testid="files:conflicts">
      <p>{t('files.conflicts', { paths: conflicts.join(', ') })}</p>
      <button type="button" disabled={busy} onclick={() => restore('keep')} data-testid="files:keep">{t('files.keep')}</button>
      <button type="button" disabled={busy} onclick={() => restore('overwrite')} data-testid="files:overwrite">{t('files.overwrite')}</button>
      <button type="button" disabled={busy} onclick={() => (conflicts = [])}>{t('files.cancel')}</button>
    </div>
  {:else if live}
    <button type="button" disabled={busy} onclick={() => restore('ask')} data-testid="files:restore">
      {t(interrupted ? 'files.resume' : redo ? 'files.redo' : 'proposal.undo')}
    </button>
  {/if}
</div>

<style>
  .files { max-width: 100%; margin: 4px 0; padding: 8px 10px; font-size: .82rem; color: var(--ink); background: color-mix(in srgb, var(--aqua) 8%, var(--field)); border: 1px solid color-mix(in srgb, var(--aqua) 22%, var(--line)); border-radius: 12px; }
  p { margin: 4px 0; overflow-wrap: anywhere; }
  .head { display: flex; align-items: center; gap: 6px; }
  ul { list-style: none; margin: 4px 0; padding: 0; }
  li { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; }
  li pre, li p { flex-basis: 100%; }
  .path { padding: 0; color: var(--ink); background: none; border: 0; text-align: start; text-decoration: underline; overflow-wrap: anywhere; }
  .path:disabled { text-decoration: none; }
  pre { max-height: 220px; margin: 2px 0 6px; padding: 6px 8px; overflow: auto; font-size: .76rem; background: var(--field); border-radius: 8px; }
  .add { background: color-mix(in srgb, var(--aqua) 22%, transparent); }
  .remove { opacity: .65; text-decoration: line-through; }
  button:not(.path) { margin-inline-end: 6px; padding: 2px 10px; color: var(--ink); background: var(--raised); border: 1px solid var(--line); border-radius: 8px; }
  .muted { color: var(--muted); }
</style>

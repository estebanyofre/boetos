<script lang="ts">
  import PathInput from './PathInput.svelte';
  import Btn from '../shared/Btn.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { McpSandboxView } from '../shared/ipc.generated';

  /**
   * Qué puede tocar un servidor MCP local. `value` en `null` es el modo de confianza: el programa
   * corre con todos los permisos de la persona. Solo edita; guardar es de quien lo usa. Al apagar y
   * volver a prender el aislamiento se recupera lo que ya estaba elegido.
   */
  let { value = $bindable() }: { value: McpSandboxView | null } = $props();

  let last: McpSandboxView = { network: true, folders: [] };

  function toggle(on: boolean) {
    if (value) last = $state.snapshot(value);
    value = on ? last : null;
  }
</script>

<div class="isolation">
  <label class="check"><input type="checkbox" data-testid="mcp-isolated" checked={value !== null} onchange={e => toggle(e.currentTarget.checked)} /> {t('mcp.isolate')}</label>
  {#if value}
    <p>{t('mcp.isolateHelp')}</p>
    <label class="check"><input type="checkbox" data-testid="mcp-network" bind:checked={value.network} /> {t('mcp.network')}</label>
    {#each value.folders as folder, index}
      <div class="folder">
        <PathInput mode="folder" required title={t('mcp.folder')} label={t('mcp.folder')} bind:value={folder.path} testid={`mcp-folder-${index}`} />
        <label class="check"><input type="checkbox" data-testid={`mcp-folder-write-${index}`} bind:checked={folder.write} /> {t('mcp.folderWrite')}</label>
        <Btn icon="trash" label={t('mcp.folderRemove')} variant="plain" type="button" data-testid={`mcp-folder-remove-${index}`} onclick={() => value?.folders.splice(index, 1)} />
      </div>
    {/each}
    {#if value.folders.length < 10}
      <Btn icon="plus" label={t('mcp.folderAdd')} variant="outline" type="button" data-testid="mcp-folder-add" onclick={() => value?.folders.push({ path: '', write: false })} />
    {/if}
  {:else}
    <p class="danger">{t('mcp.trusted')}</p>
  {/if}
</div>

<style>
  .isolation { display: grid; gap: 10px; justify-items: start; }
  .folder { display: grid; gap: 6px; width: 100%; padding-left: 10px; border-left: 2px solid var(--line); justify-items: start; }
  .folder :global(.path-input) { width: 100%; }
  p, label { color: var(--muted); font-size: .88rem; margin: 0; }
  .danger { color: #ffbbaa; }
</style>

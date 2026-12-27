<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import { native } from '../shared/visual-host';

  /**
   * Campo de ruta con un botón que abre el explorador del sistema operativo para elegir una
   * carpeta (`mode="folder"`) o un archivo (`mode="file"`, opcionalmente limitado a
   * `extensions` sin el punto). Escribir la ruta a mano sigue siendo posible. Fuera de la app
   * de escritorio no hay explorador y solo queda el campo.
   */
  let {
    value = $bindable(''),
    mode,
    title = '',
    label = undefined,
    extensions = [],
    testid,
    placeholder = '',
    required = false,
    maxlength = 1000,
    onblur = () => {},
  }: {
    value?: string;
    mode: 'folder' | 'file';
    title?: string;
    /** Nombre accesible del campo, si no está dentro de un `<label>`. */
    label?: string;
    extensions?: string[];
    testid: string;
    placeholder?: string;
    required?: boolean;
    maxlength?: number;
    onblur?: () => void;
  } = $props();

  let busy = $state(false);
  let failed = $state(false);

  async function browse() {
    busy = true;
    failed = false;
    try {
      const picked = await invoke<string | null>('pick_path', { mode, title, extensions });
      if (picked) {
        value = picked;
        onblur();
      }
    } catch {
      failed = true;
    } finally {
      busy = false;
    }
  }
</script>

<span class="path-input">
  <input {required} {maxlength} {placeholder} spellcheck="false" autocomplete="off" aria-label={label} bind:value {onblur} data-testid={testid} />
  {#if native}
    <button type="button" class="browse" disabled={busy} data-testid={`${testid}-browse`} onclick={browse}
      title={t(mode === 'folder' ? 'path.pickFolder' : 'path.pickFile')} aria-label={t(mode === 'folder' ? 'path.pickFolder' : 'path.pickFile')}>
      <Icon name={mode === 'folder' ? 'folder' : 'file'} size={18} />
    </button>
  {/if}
</span>
{#if failed}<span class="host-error inline" role="alert" data-testid={`${testid}-error`}>{t('path.error')}</span>{/if}

<style>
  .path-input { display: flex; gap: 6px; align-items: stretch; }
  .path-input input { flex: 1; min-width: 0; padding: 8px; font: inherit; font-size: .95rem; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; }
  .path-input input:focus-visible { outline: 2px solid var(--aqua); outline-offset: 1px; }
  .browse { flex: none; display: grid; place-items: center; width: 38px; color: var(--aqua); background: var(--surface); border: 1px solid var(--outline); border-radius: 8px; cursor: pointer; }
  .browse:hover:not(:disabled) { background: rgba(120, 220, 230, .12); }
  .browse:disabled { opacity: .5; cursor: progress; }
</style>

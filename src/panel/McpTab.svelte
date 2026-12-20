<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import type { ProfilesView } from '../shared/ipc.generated';
  import { t } from '../shared/i18n.svelte';
  import Mcp from './Mcp.svelte';

  /** Servidores MCP como pestaña propia: carga los perfiles que necesita para probar herramientas. */
  let profiles = $state<ProfilesView['profiles']>();
  let failed = $state(false);

  onMount(() => {
    invoke<ProfilesView>('list_profiles').then((view) => profiles = view.profiles).catch(() => failed = true);
  });
</script>

{#if profiles}
  <Mcp {profiles} initial={profiles[0]?.id ?? ''} />
{:else if failed}
  <p role="alert">{t('error.unknown')}</p>
{/if}

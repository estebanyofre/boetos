<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { Resolution } from '../shared/proposals';

  /** Mensaje de la persona con su decisión sobre una propuesta: una línea, nunca el JSON. */
  let { resolution }: { resolution: Resolution } = $props();
</script>

<div class="resolution" data-testid="proposal:resolution">
  <Icon name="check" size={14} />
  <span>{t(`proposal.sent.${resolution.decision}`)}</span>
</div>

<style>
  .resolution { display: inline-flex; align-items: center; gap: 6px; max-width: min(85%, 60ch); padding: 6px 12px; font-size: .84rem; background: var(--raised); border-radius: 14px 14px 4px 14px; }
</style>

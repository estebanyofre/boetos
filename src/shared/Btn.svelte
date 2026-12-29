<script lang="ts">
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Icon, { type IconName } from './Icon.svelte';

  /**
   * Botón solo de icono: el nombre va en el tooltip (`title`) y en `aria-label`, nunca como texto.
   * `variant`: `solid` (acción principal), `outline` (secundaria), `plain` (discreta) o `danger`.
   */
  let { icon, label, variant = 'plain', size = 18, ...rest }: HTMLButtonAttributes & {
    icon: IconName;
    label: string;
    variant?: 'solid' | 'outline' | 'plain' | 'danger';
    size?: number;
  } = $props();
</script>

<button {...rest} class={['icon-btn', variant, rest.class]} title={label} aria-label={label}><Icon name={icon} {size} /></button>

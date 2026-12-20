<script lang="ts">
  /**
   * El personaje del tema activo: el robot integrado (dibujado en Svelte) o el SVG de un
   * tema. Acepta las mismas propiedades que `Robot.svelte`.
   */
  import type { ComponentProps } from 'svelte';
  import Robot from './Robot.svelte';
  import ThemeCharacter from '../theme/ThemeCharacter.svelte';
  import { active } from '../theme/theme.svelte';

  let props: ComponentProps<typeof Robot> = $props();
</script>

{#if active.theme.svg}
  {@const { badge: _badge, ...rest } = props}
  <ThemeCharacter svg={active.theme.svg} {...rest}/>
{:else}
  <Robot {...props}/>
{/if}

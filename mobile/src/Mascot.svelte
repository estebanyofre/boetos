<script lang="ts">
  /** El personaje del tema elegido en la PC; sin dibujo propio, el robot de Boetos. */
  import AppMark from '../../src/shared/AppMark.svelte';
  import ThemeCharacter from '../../src/shared/theme/ThemeCharacter.svelte';
  import type { AnimationId } from '../../src/shared/avatar/catalog';
  import { look } from './theme.svelte.ts';

  let { size, pose = 'ready' }: { size: number; pose?: AnimationId } = $props();
  const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
</script>

<span class="mascot" aria-hidden="true" style="width: {size}px; height: {size}px">
  {#if look.svg}<ThemeCharacter svg={look.svg} {pose} {reduced} />{:else}<AppMark {size} />{/if}
</span>

<style>
  .mascot { flex: none; display: inline-block; }
</style>

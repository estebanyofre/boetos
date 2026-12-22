<script lang="ts">
  import { SvelteFlowProvider } from '@xyflow/svelte';
  import CanvasFlow from './CanvasFlow.svelte';
  import type { ComponentProps } from 'svelte';

  /** Envuelve el lienzo en el proveedor de xyflow (necesario para convertir coordenadas de pantalla). */
  let props: ComponentProps<typeof CanvasFlow> = $props();
  /** Hasta la primera posición calculada no se monta el lienzo: así `fitView` encuadra el grafo real. */
  const key = $derived(props.definition.id);
</script>

{#key key}
  <SvelteFlowProvider><CanvasFlow {...props} /></SvelteFlowProvider>
{/key}

<script lang="ts">
  import { SvelteFlow, Background, Controls, MiniMap, MarkerType, type Edge, type Node } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
  import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';
  import { t } from '../shared/i18n.svelte';
  import NodeCard from './NodeCard.svelte';
  import { buildFlow, savedPosition } from './graph';
  import { autoLayout } from './layout';

  /** Lienzo de solo lectura: el grafo del workflow, con la traza del run elegido encima. */
  let { definition, catalog, steps, selected, onselect }: {
    definition: Workflow;
    catalog: Map<string, ComponentSpec>;
    steps: StepRecord[] | null;
    selected: string | null;
    onselect: (id: string | null) => void;
  } = $props();

  const nodeTypes = { step: NodeCard };
  let nodes = $state.raw<Node[]>([]);
  let edges = $state.raw<Edge[]>([]);
  let token = 0;
  /** Hasta la primera posición calculada no se monta el lienzo: así itView encuadra el grafo real. */
  let ready = $state(false);
  let shownFor = '';

  const dash: Record<string, string> = { success: '', error: 'stroke-dasharray:7 5;', always: 'stroke-dasharray:2 5;' };

  $effect(() => {
    const flow = buildFlow(definition, catalog, steps);
    const keep = new Set(flow.nodes.filter((node) => savedPosition(definition, node.data.nodeId)).map((node) => node.id));
    const mine = ++token;
    if (shownFor !== definition.id) {
      shownFor = definition.id;
      ready = false;
    }
    const pick = selected;
    void autoLayout(flow, keep).then((laid) => {
      if (mine !== token) return;
      ready = true;
      nodes = laid.nodes.map((node) => ({
        id: node.id, type: node.type, position: node.position, data: node.data,
        width: node.width, height: node.height, selected: node.data.nodeId === pick && !node.data.isTrigger,
      }));
      edges = laid.edges.map((edge) => ({
        id: edge.id, source: edge.source, target: edge.target, sourceHandle: edge.sourceHandle,
        label: edge.label, animated: false,
        markerEnd: { type: MarkerType.ArrowClosed },
        class: `wf-edge ${edge.when}${edge.walked ? ' walked' : ''}`,
        style: dash[edge.when],
      }));
    });
  });
</script>

<div class="wf-canvas" data-testid="wf:canvas">
  {#if ready}{#key definition.id}<SvelteFlow bind:nodes bind:edges {nodeTypes} fitView minZoom={0.2}
    nodesDraggable={false} nodesConnectable={false} elementsSelectable={true} deleteKey={null}
    proOptions={{ hideAttribution: true }}
    onnodeclick={({ node }) => onselect((node.data as { nodeId: string }).nodeId)}
    onpaneclick={() => onselect(null)}>
    <Background gap={22} />
    <Controls showLock={false} />
    <MiniMap pannable zoomable ariaLabel={t('wf.minimap')} />
  </SvelteFlow>{/key}{/if}
</div>

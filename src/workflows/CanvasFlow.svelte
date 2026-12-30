<script lang="ts">
  import {
    SvelteFlow, Background, Controls, MiniMap, MarkerType, useSvelteFlow, type Edge, type Node, type OnConnectEnd,
  } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
  import type { StepRecord } from '../shared/workflow-ipc/StepRecord';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';
  import { t } from '../shared/i18n.svelte';
  import { tick } from 'svelte';
  import NodeCard from './NodeCard.svelte';
  import NoteCard from './NoteCard.svelte';
  import { type DiffMark, connectionProblem, notes as notesOf, positions } from './edit';
  import { buildFlow, savedPosition } from './graph';
  import { autoLayout } from './layout';

  /**
   * El lienzo. De solo lectura muestra el grafo y la traza; editable permite arrastrar,
   * conectar (con `isValidConnection` según el modelo), soltar un cable en el vacío para
   * abrir la paleta, seleccionar varios (Mayús + arrastrar) y moverlos con el puntero o las flechas.
   */
  let {
    definition, catalog, steps, selected, onselect, editable = false, marks, problems, pinned,
    onconnect, onmove, onpalette, ondeleteedge,
  }: {
    definition: Workflow;
    catalog: Map<string, ComponentSpec>;
    steps: StepRecord[] | null;
    selected: string[];
    onselect: (ids: string[]) => void;
    editable?: boolean;
    marks?: Map<string, DiffMark>;
    problems?: Map<string, string[]>;
    pinned?: Set<string>;
    onconnect?: (from: string, port: string | null, to: string) => void;
    onmove?: (moves: { id: string; x: number; y: number }[]) => void;
    onpalette?: (at: { x: number; y: number }, from: string | null, port: string | null) => void;
    ondeleteedge?: (from: string, port: string | null, to: string) => void;
  } = $props();

  const nodeTypes = { step: NodeCard, note: NoteCard };
  const { screenToFlowPosition } = useSvelteFlow();
  let nodes = $state.raw<Node[]>([]);
  let edges = $state.raw<Edge[]>([]);
  let token = 0;
  /** Hasta la primera posición calculada no se monta el lienzo: así itView encuadra el grafo real. */
  let ready = $state(false);
  let selectedEdge = $state<{ from: string; port: string | null; to: string } | null>(null);

  /**
   * Lo último que el lienzo dijo tener elegido. Vuelve a informarlo cuando cambia `selected`, antes
   * de redibujar: solo un cambio suyo cuenta, o pisaría la selección que se acaba de hacer afuera.
   */
  let reported = '';
  const dash: Record<string, string> = { success: '', error: 'stroke-dasharray:7 5;', always: 'stroke-dasharray:2 5;' };

  $effect(() => {
    const flow = buildFlow(definition, catalog, steps, { marks, problems, pinned });
    const have = positions(definition);
    const keep = new Set(flow.nodes.filter((node) => have[node.id] || savedPosition(definition, node.data.nodeId)).map((node) => node.id));
    const mine = ++token;
    const picked = new Set(selected);
    const stickies = notesOf(definition);
    void autoLayout(flow, keep).then((laid) => {
      if (mine !== token) return;
      ready = true;
      const placed: Node[] = laid.nodes.map((node) => ({
        id: node.id, type: node.type, position: node.position, data: node.data,
        width: node.width, height: node.height,
        selected: picked.has(node.id) || (!node.data.isTrigger && picked.has(node.data.nodeId)),
      }));
      for (const note of stickies) {
        placed.push({
          id: `note:${note.id}`, type: 'note', position: { x: note.x, y: note.y }, width: 200, height: 90,
          data: { noteId: note.id, text: note.text, editable }, selected: picked.has(note.id),
        });
      }
      nodes = placed;
      edges = laid.edges.map((edge) => ({
        id: edge.id, source: edge.source, target: edge.target, sourceHandle: edge.sourceHandle,
        label: edge.label, animated: false, markerEnd: { type: MarkerType.ArrowClosed },
        class: `wf-edge ${edge.when}${edge.walked ? ' walked' : ''}`, style: dash[edge.when],
        data: { port: edge.sourceHandle === 'out' ? null : edge.sourceHandle },
      }));
    });
  });

  const hasProblem = (from: string, port: string | null, to: string) => connectionProblem(definition, from, port, to, catalog) !== null;

  const connectEnd: OnConnectEnd = (event, state) => {
    if (!editable || state.isValid || state.toNode) return;
    const point = 'changedTouches' in event ? event.changedTouches[0] : event;
    const from = state.fromNode?.id ?? null;
    const port = state.fromHandle?.id && state.fromHandle.id !== 'out' ? state.fromHandle.id : null;
    onpalette?.(screenToFlowPosition({ x: point.clientX, y: point.clientY }), from, port);
  };

  const moved = (list: Node[]) => onmove?.(list.map((node) => ({ id: node.id, x: node.position.x, y: node.position.y })));

  function keydown(event: KeyboardEvent) {
    if (!editable) return;
    const target = event.target as HTMLElement;
    if (['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) return;
    // Las flechas mueven la selección dentro del lienzo, que no avisa: se anota después.
    if (event.key.startsWith('Arrow')) {
      void tick().then(() => moved(nodes.filter((node) => node.selected)));
      return;
    }
    if (event.key !== 'Delete' && event.key !== 'Backspace') return;
    if (selectedEdge) {
      ondeleteedge?.(selectedEdge.from, selectedEdge.port, selectedEdge.to);
      selectedEdge = null;
      event.preventDefault();
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="wf-canvas" data-testid="wf:canvas" data-editable={editable} onkeydown={keydown}>
  {#if ready}<SvelteFlow bind:nodes bind:edges {nodeTypes} fitView minZoom={0.2} nodesDraggable={editable} nodesConnectable={editable}
    elementsSelectable={true} deleteKey={null} selectionKey="Shift" multiSelectionKey={['Meta', 'Control']}
    isValidConnection={(connection) => !hasProblem(connection.source, connection.sourceHandle === 'out' ? null : (connection.sourceHandle ?? null), connection.target)}
    proOptions={{ hideAttribution: true }}
    onconnect={(connection) => onconnect?.(connection.source, connection.sourceHandle === 'out' ? null : (connection.sourceHandle ?? null), connection.target)}
    onconnectend={connectEnd}
    onnodedragstop={({ nodes: dragged }) => moved(dragged)}
    onselectiondragstop={(_event, dragged) => moved(dragged)}
    onselectionchange={({ nodes: chosen }) => {
      const ids = chosen.map((node) => (node.id.startsWith('note:') ? node.id.slice(5) : node.id.startsWith('t:') ? node.id : (node.data as { nodeId: string }).nodeId));
      if (ids.join() === reported) return;
      reported = ids.join();
      if (reported !== selected.join()) onselect(ids);
    }}
    onedgeclick={({ edge }) => (selectedEdge = { from: edge.source, port: (edge.data as { port: string | null } | undefined)?.port ?? null, to: edge.target })}
    onpaneclick={() => { selectedEdge = null; reported = ''; onselect([]); }}>
    <Background gap={22} />
    <Controls showLock={false} />
    <MiniMap pannable zoomable ariaLabel={t('wf.minimap')} />
  </SvelteFlow>{/if}
</div>

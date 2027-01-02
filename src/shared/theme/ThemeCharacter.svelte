<script lang="ts">
  /**
   * Dibuja el `character.svg` de un tema y lo anima con las mismas poses que el robot
   * integrado. El host ya validó el SVG (sin scripts, `on*` ni referencias externas).
   *
   * Contrato del dibujo (ver Docs/ANIMATION_CATALOG.md#temas-de-personaje): `viewBox`
   * 0 0 200 200 y un elemento `.body-rig`; opcionales `.left-arm`, `.right-arm`, `.head`,
   * `.eyes`, `.typing`, `.stars`, `.dust`, `.gear`, `.clock`, `.waves`, `.sleep`. Los
   * elementos con `data-eyes="happy sad wide focus sleep neutral"` solo se ven con esa
   * expresión y los de `data-pose="success …"` solo en esas poses. Cada grupo que gira
   * fija su `transform-origin` en el propio dibujo.
   */
  import { onDestroy } from 'svelte';
  import type { AnimationId } from '../avatar/catalog';
  import { t } from '../i18n.svelte';
  import { animatePose } from '../avatar/svg-motion';
  import { motionStyle } from '../motion';

  let {
    svg: markup, pose: requestedPose = 'ready', visible = true, reduced = false, replay = 0,
    greeting = false, beat = 0, tilt = 0, grip, gaze = { x: 0, y: 0 },
  }: {
    svg: string;
    pose?: AnimationId;
    visible?: boolean;
    reduced?: boolean;
    replay?: number;
    greeting?: boolean;
    beat?: number;
    tilt?: number;
    grip?: { x: number; y: number };
    gaze?: { x: number; y: number };
  } = $props();

  const noReducedPose = new Set<AnimationId>(['look', 'tap', 'falling', 'landing']);
  let pose = $derived(reduced && noReducedPose.has(requestedPose) ? 'ready' :
    reduced && requestedPose === 'grabbed' ? 'held' : requestedPose);
  let eyes = $derived(
    pose === 'standby' ? 'sleep' :
    pose === 'success' || pose === 'success_soft' || pose === 'landing' ? 'happy' :
    ['grabbed', 'held', 'dragged', 'falling', 'tap', 'warning', 'listening', 'approval'].includes(pose) ? 'wide' :
    pose === 'error' ? 'sad' :
    ['thinking', 'analyzing', 'executing', 'tooling'].includes(pose) ? 'focus' : 'neutral',
  );
  let host: HTMLDivElement;
  let stop = () => {};
  let typing: Animation | undefined;

  /** El SVG montado dentro de `host`, o `undefined` si el dibujo no tiene raíz `<svg>`. */
  function drawing() {
    return host?.querySelector('svg') ?? undefined;
  }

  $effect(() => {
    // El dibujo cambia con el tema: se vuelve a montar y las poses se reaplican.
    host.innerHTML = markup;
    const root = drawing();
    if (!root) return;
    root.removeAttribute('width');
    root.removeAttribute('height');
    // La raíz no puede traer estilo propio ni clases de la app: la dimensiona este componente.
    root.removeAttribute('style');
    root.removeAttribute('class');
    root.setAttribute('aria-hidden', 'true');
  });

  $effect(() => {
    void markup; // un dibujo nuevo reaplica pose y expresión
    const root = drawing();
    if (!root) return;
    root.dataset.pose = pose;
    root.dataset.motion = String(visible && !reduced);
    for (const item of root.querySelectorAll<SVGElement>('[data-eyes]')) {
      item.style.display = (item.dataset.eyes ?? '').split(/\s+/).includes(eyes) ? '' : 'none';
    }
    for (const item of root.querySelectorAll<SVGElement>('[data-pose]')) {
      if (item === root) continue;
      item.style.display = (item.dataset.pose ?? '').split(/\s+/).includes(pose) ? '' : 'none';
    }
  });

  $effect(() => {
    const options = { markup, pose, visible, reduced, greeting, replay };
    const root = drawing();
    stop();
    if (!root || !root.querySelector('.body-rig')) return;
    const before = root.querySelector('.body-rig');
    const from = before && getComputedStyle(before).transform;
    if (options.visible && !options.reduced) {
      stop = animatePose(root as SVGSVGElement, options.pose, options.greeting, from ?? 'none');
    }
  });

  $effect(() => {
    typing?.cancel();
    const root = drawing();
    if (pose === 'executing' && beat > 0 && visible && !reduced && root) {
      typing = root.querySelector('.typing')?.animate([
        { transform: 'translateY(0)' }, { transform: 'translateY(4px)' }, { transform: 'translateY(0)' },
      ], { duration: 220, easing: 'ease-out' });
    }
    return () => typing?.cancel();
  });

  $effect(() => {
    void markup;
    const swing = visible && !reduced ? tilt : 0;
    // El dibujo mide 200 × 200 unidades: el origen del péndulo va en porcentaje del contenedor.
    host.style.transformOrigin = grip ? `${grip.x / 2}% ${grip.y / 2}%` : '50% 24.5%';
    host.style.transform = `rotate(${swing}deg)`;
    const face = drawing()?.querySelector<SVGElement>('.face');
    if (face) face.style.transform = pose === 'look' && !reduced ? `translate(${gaze.x}px, ${gaze.y}px)` : '';
  });

  onDestroy(() => stop());
</script>

<div bind:this={host} class="theme-character" role="img" aria-label={t(`avatar.pose.${pose}.label`)}
  data-pose={pose} style={motionStyle}></div>

<style>
  /* Nada del tema se pinta ni recibe clics fuera de este margen, ni con `position: fixed`
     ni con geometría o transformaciones enormes (ver Docs/SECURITY_MODEL.md). */
  .theme-character { width: 100%; height: 100%; contain: layout; clip-path: inset(-15%); }
  .theme-character :global(svg) { width: 100%; height: 100%; display: block; overflow: visible; --prop: #a6fff2; }
  .theme-character :global(.body-rig) { transform-box: view-box; }
  .theme-character[data-pose='thinking'] :global(.left-arm) { transform: rotate(-84deg) translate(3px, -5px); }
  .theme-character[data-pose='thinking'] :global(.head) { transform: rotate(5deg); }
  .theme-character:is([data-pose='analyzing'], [data-pose='executing']) :global(.left-arm) { transform: rotate(-45deg); }
  .theme-character:is([data-pose='analyzing'], [data-pose='executing']) :global(.right-arm) { transform: rotate(45deg); }
  .theme-character:is([data-pose='success'], [data-pose='success_soft'], [data-pose='stopping']) :global(.right-arm) { transform: rotate(-100deg); }
  .theme-character:is([data-pose='held'], [data-pose='grabbed'], [data-pose='falling']) :global(.left-arm) { transform: rotate(125deg); }
  .theme-character:is([data-pose='held'], [data-pose='grabbed'], [data-pose='falling']) :global(.right-arm) { transform: rotate(-125deg); }
  .theme-character[data-pose='dragged'] :global(.body-rig) { transform: rotate(-7deg); }
  .theme-character[data-pose='held'] :global(.body-rig) { transform: translateY(-5px); }
  .theme-character[data-pose='approval'] :global(.right-arm) { transform: rotate(-100deg); }
  .theme-character:is([data-pose='standby'], [data-pose='error']) :global(.head) { transform: translateY(4px); }
  .theme-character[data-pose='warning'] :global(.head) { transform: rotate(-8deg); }
</style>

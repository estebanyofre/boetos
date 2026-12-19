<script lang="ts">
  import { onMount } from 'svelte';
  import { Spring } from 'svelte/motion';
  import Robot from '../shared/avatar/Robot.svelte';
  import { avatarProjection, ready } from '../shared/avatar/projection';
  import { listen } from '@tauri-apps/api/event';
  import { playEffectSound, playPoseSound } from '../shared/avatar/sfx';
  import { spring } from '../shared/motion';
  import {
    beginGesture, native, setHitMask, showAvatarMenu, watchAvatarScale, watchDemoFragments, watchChatPhase, watchListening, watchReducedMotion, watchWake, watchShell, type Point,
  } from '../shared/visual-host';

  // Silueta para la región nativa de la ventana: en Windows `SetWindowRgn` recorta TODO
  // lo dibujado a la unión de estas elipses, así que deben cubrir el robot completo en
  // todas las poses (antenas, orejas, brazos rotados hasta ±131° y salto de ±8px),
  // con margen para que los bordes de las elipses no corten manos ni pies.
  const silhouette = [
    { x: 42, y: 6, width: 28, height: 34 },    // antena izquierda (salto: sube hasta y≈8)
    { x: 130, y: 6, width: 28, height: 34 },   // antena derecha
    { x: 16, y: 18, width: 168, height: 100 }, // cabeza + orejas + manos levantadas (saludo, held)
    { x: 16, y: 82, width: 168, height: 92 },  // torso + brazos abiertos y manos abajo
    { x: 48, y: 140, width: 104, height: 42 }, // pies (aterrizaje y arrastre)
  ];
  const pendulum = new Spring(0, spring.gentle);
  let surface: HTMLDivElement;
  let visual = $state(ready);
  let visible = $state(false);
  let mic = $state(false);
  /** Efecto de presencia en curso: aparece, se desvanece o ninguno. */
  let fx = $state<'appear' | 'vanish' | ''>('');
  let fxTimer: number | undefined;
  const sparks = Array.from({ length: 10 }, (_, i) => i * 36 + (i % 2 ? 9 : 0));
  /** Dispara un efecto de presencia (visual y sonoro); el visual dura `ms` y vuelve a la nada. */
  function runFx(effect: 'appear' | 'vanish', ms: number) {
    clearTimeout(fxTimer);
    fx = effect;
    playEffectSound(effect);
    if (effect === 'appear') fxTimer = window.setTimeout(() => { fx = ''; }, ms);
  }
  let stopSounds: (() => void) | undefined;
  let reduced = $state(false);
  let grip = $state<Point>();
  let gaze = $state({ x: 0, y: 0 });
  let beat = $state(0);
  let fragment: number | undefined;
  const projection = avatarProjection((value) => visual = value);

  function coordinates() {
    const bounds = surface.getBoundingClientRect();
    const scale = Math.min(bounds.width, bounds.height) / 200;
    const x = bounds.left + (bounds.width - scale * 200) / 2;
    const y = bounds.top + (bounds.height - scale * 200) / 2;
    return { scale, x, y };
  }

  function point(event: MouseEvent) {
    const { scale, x, y } = coordinates();
    return { x: (event.clientX - x) / scale, y: (event.clientY - y) / scale };
  }

  function hits({ x, y }: Point) {
    return silhouette.some(({ x: left, y: top, width, height }) =>
      ((x - left - width / 2) / (width / 2)) ** 2 + ((y - top - height / 2) / (height / 2)) ** 2 <= 1);
  }

  function pointerDown(event: PointerEvent) {
    if (!native || event.button !== 0 || !event.isPrimary || !hits(point(event))) return;
    event.preventDefault();
    grip = point(event);
    void beginGesture({ x: event.clientX, y: event.clientY }, (velocity) => {
      if (visible && !reduced && ['dragged', 'grabbed', 'held'].includes(visual.pose)) {
        pendulum.target = Math.max(-18, Math.min(18, -velocity.x / 55));
      }
    }).catch(console.error);
  }

  function pointerMove(event: PointerEvent) {
    if (!visible) return;
    const position = point(event);
    projection.hover(hits(position));
    if (visual.pose === 'look') {
      gaze = { x: (position.x - 100) / 14, y: (position.y - 80) / 18 };
    }
  }

  function click(event: PointerEvent) {
    if (native || event.button !== 0 || !event.isPrimary || !hits(point(event))) return;
    projection.gesture('gesture_click');
    window.open('./panel.html', 'boetos-panel');
  }

  function contextMenu(event: MouseEvent) {
    if (!native || !hits(point(event))) return;
    event.preventDefault();
    void showAvatarMenu().catch(console.error);
  }

  onMount(() => {
    let maskFrame = 0;
    /**
     * Recalcula la máscara con la geometría vigente del viewport (px lógicos: el host
     * los multiplica por el `scale_factor`). Agrupa los avisos en un frame; la observa
     * el `ResizeObserver` (medición inicial incluida) y el evento `avatar_scale`,
     * así la máscara inicial y dinámica coinciden siempre con el viewport de 64–256.
     */
    function syncMask() {
      if (maskFrame) return;
      maskFrame = requestAnimationFrame(() => {
        maskFrame = 0;
        const { scale, x, y } = coordinates();
        if (scale <= 0) return;
        void setHitMask(silhouette.map((item) => ({
          x: x + item.x * scale, y: y + item.y * scale,
          width: item.width * scale, height: item.height * scale,
        }))).catch(console.error);
      });
    }
    const dispose = watchShell('avatar', {
      activity: projection.activity,
      visibility(value) {
        const appeared = value && !visible;
        visible = value;
        if (appeared) runFx('appear', 1200);
        if (!value) void pendulum.set(0, { instant: true });
        projection.visible(value);
      },
      gesture(event, position) {
        const { scale, x, y } = coordinates();
        grip = { x: (position.x - x) / scale, y: (position.y - y) / scale };
        if (event !== 'gesture_hang_started' && event !== 'gesture_drag_started') {
          void pendulum.set(0, { instant: true });
        }
        projection.gesture(event);
      },
      error: console.error,
    });
    const stopScale = watchAvatarScale(() => syncMask());
    const stopMotion = watchReducedMotion((value) => {
      reduced = value;
      if (value) void pendulum.set(0, { instant: true });
      projection.reduced(value);
    });
    const stopChat = watchChatPhase((value) => projection.chat(value));
    const stopListening = watchListening((value) => { mic = value; projection.listening(value); });
    const stopWake = watchWake(() => projection.wake());
    const stopVanish = native ? listen('avatar_vanish', () => runFx('vanish', 900)) : undefined;
    let lastPose: string | undefined;
    stopSounds = $effect.root(() => {
      $effect(() => {
        const pose = visual.pose;
        if (pose === lastPose) return;
        lastPose = pose;
        if (visible) playPoseSound(pose);
      });
    });
    const stopFragments = watchDemoFragments((value) => {
      if (visible && value !== fragment) beat += 1;
      fragment = value;
    });
    const resize = new ResizeObserver(syncMask);
    resize.observe(surface);
    return () => {
      cancelAnimationFrame(maskFrame);
      resize.disconnect();
      void stopScale.then((stop) => stop());
      stopMotion();
      stopListening();
      stopWake();
      void stopVanish?.then((stop) => stop());
      stopSounds?.();
      stopChat();
      stopFragments();
      projection.dispose();
      dispose();
    };
  });
</script>

<div class="surface" bind:this={surface}>
  <div class="body" data-fx={fx || undefined} data-testid="avatar-body">
    <Robot pose={visual.pose} {visible} {reduced} greeting={visual.greeting} replay={visual.replay}
      {beat} {gaze} {grip} tilt={pendulum.current} badge={visual.badge}/>
  </div>
  {#if fx}
    <div class="fx" data-fx={fx} aria-hidden="true" data-testid="avatar-fx">
      {#if !reduced}
        <span class="ring"></span>
        {#each sparks as angle (angle)}<span class="spark" style:--a="{angle}deg"></span>{/each}
      {/if}
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions (native pointer surface; keyboard uses tray and shortcut) -->
  <div class="pointer-surface" onpointerdown={pointerDown} onpointermove={pointerMove}
    onpointerleave={() => projection.hover(false)} onpointerup={click} oncontextmenu={contextMenu}></div>
  {#if mic}
    <span class="mic-badge" data-testid="avatar-mic" role="img" aria-label="Micrófono activo">
      <svg viewBox="0 0 24 24" width="62%" height="62%" fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <rect x="9" y="3" width="6" height="11" rx="3" fill="#fff"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>
      </svg>
    </span>
  {/if}
  {#if !native}
    <a class="browser-keyboard" href="./panel.html" target="boetos-panel">Abrir conversación con Boetos</a>
  {/if}
</div>

<style>
  :global(html), :global(body), :global(#app) { width: 100%; height: 100%; margin: 0; overflow: hidden; background: transparent; }
  .surface { position: relative; width: 100%; height: 100%; overflow: hidden; user-select: none; }
  .mic-badge { position: absolute; bottom: 12%; right: 24%; display: grid; place-items: center; width: 14%; aspect-ratio: 1; border-radius: 50%; background: #e5233a; border: 2px solid #fff; box-shadow: 0 0 0 0 rgba(229, 35, 58, .7); animation: mic-pulse 1.4s ease-out infinite; pointer-events: none; }
  @keyframes mic-pulse { to { box-shadow: 0 0 0 10px rgba(229, 35, 58, 0); } }
  @media (prefers-reduced-motion: reduce) { .mic-badge { animation: none; } }
  .surface { container-type: size; }
  .body { position: absolute; inset: 0; }
  /* Materializarse: nace brillante y desenfocado, y se asienta con un pequeño rebote. */
  .body[data-fx='appear'] { animation: materialize .8s cubic-bezier(.2, .9, .3, 1.25) both; }
  /* Desvanecerse: se encoge hacia el centro con un destello. */
  .body[data-fx='vanish'] { animation: dematerialize .85s cubic-bezier(.5, 0, .75, .4) forwards; }
  @keyframes materialize {
    0% { opacity: 0; transform: scale(.55); filter: blur(8px) brightness(2.6) saturate(1.6); }
    55% { opacity: 1; transform: scale(1.06); filter: blur(0) brightness(1.5); }
    100% { opacity: 1; transform: scale(1); filter: none; }
  }
  @keyframes dematerialize {
    0% { opacity: 1; transform: scale(1); filter: none; }
    35% { opacity: 1; transform: scale(1.05); filter: brightness(1.8); }
    100% { opacity: 0; transform: scale(.35); filter: blur(8px) brightness(2.6) saturate(1.6); }
  }
  .fx { position: absolute; inset: 0; pointer-events: none; }
  .ring { position: absolute; left: 50%; top: 52%; width: 52cqw; aspect-ratio: 1; margin: -26cqw 0 0 -26cqw; border-radius: 50%; border: 3px solid #a6fff2; box-shadow: 0 0 14px #53e0d0, inset 0 0 14px #53e0d0; opacity: 0; }
  .fx[data-fx='appear'] .ring { animation: ring-out .8s ease-out .1s both; }
  .fx[data-fx='vanish'] .ring { animation: ring-in .8s ease-in both; }
  @keyframes ring-out { 0% { transform: scale(.3); opacity: .9; } 100% { transform: scale(1.5); opacity: 0; } }
  @keyframes ring-in { 0% { transform: scale(1.5); opacity: 0; } 30% { opacity: .9; } 100% { transform: scale(.2); opacity: 0; } }
  .spark { position: absolute; left: 50%; top: 52%; width: 5cqw; aspect-ratio: 1; margin: -2.5cqw 0 0 -2.5cqw; border-radius: 50%; background: #e9fffb; box-shadow: 0 0 8px 2px #53e0d0; opacity: 0; transform: rotate(var(--a)) translateX(var(--from)); }
  .fx[data-fx='appear'] .spark { --from: 36cqw; --to: 4cqw; animation: spark-move .75s ease-out both; }
  .fx[data-fx='vanish'] .spark { --from: 4cqw; --to: 36cqw; animation: spark-move .8s ease-out both; }
  @keyframes spark-move { 0% { opacity: 0; transform: rotate(var(--a)) translateX(var(--from)) scale(.4); } 25% { opacity: 1; } 100% { opacity: 0; transform: rotate(var(--a)) translateX(var(--to)) scale(1); } }
  @media (prefers-reduced-motion: reduce) { .body[data-fx] { animation-duration: .2s; } }
  .pointer-surface { position: absolute; inset: 0; touch-action: none; }
  .browser-keyboard { position: absolute; top: 8px; left: 8px; padding: 8px; color: #edfaf8; background: #10252f; }
  .browser-keyboard:not(:focus) { clip-path: inset(50%); width: 1px; height: 1px; overflow: hidden; }
</style>

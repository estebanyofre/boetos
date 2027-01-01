<script lang="ts">
  import { onMount } from 'svelte';
  import { Spring } from 'svelte/motion';
  import Character from '../shared/avatar/Character.svelte';
  import { active, watchTheme } from '../shared/theme/theme.svelte';
  import { avatarProjection, ready } from '../shared/avatar/projection';
  import type { DelegationStage } from '../shared/avatar/catalog';
  import { listen } from '@tauri-apps/api/event';
  import { invoke } from '@tauri-apps/api/core';
  import { playEffectSound, playPoseSound } from '../shared/avatar/sfx';
  import { spring } from '../shared/motion';
  import { t } from '../shared/i18n.svelte';
  import { watchLanguage } from '../shared/language';
  import {
    beginGesture, native, setHitMask, showAvatarMenu, watchAvatarScale, watchDemoFragments, watchChatPhase, watchListening, watchReducedMotion, watchWake, watchShell, requestStopListening, type Point,
  } from '../shared/visual-host';

  // Silueta para la región nativa de la ventana: en Windows `SetWindowRgn` recorta TODO
  // lo dibujado a la unión de estas elipses, así que deben cubrir el robot completo en
  // todas las poses (antenas, orejas, brazos rotados hasta ±131° y salto de ±8px),
  // con margen para que los bordes de las elipses no corten manos ni pies.
  const robotSilhouette = [
    { x: 42, y: 6, width: 28, height: 34 },    // antena izquierda (salto: sube hasta y≈8)
    { x: 130, y: 6, width: 28, height: 34 },   // antena derecha
    { x: 16, y: 18, width: 168, height: 100 }, // cabeza + orejas + manos levantadas (saludo, held)
    { x: 16, y: 82, width: 168, height: 92 },  // torso + brazos abiertos y manos abajo
    { x: 48, y: 140, width: 104, height: 42 }, // pies (aterrizaje y arrastre)
  ];
  /** Zona clicable: la del tema si la define; si no, la del robot integrado. */
  let silhouette = $derived(active.theme.silhouette.length ? active.theme.silhouette : robotSilhouette);
  const pendulum = new Spring(0, spring.gentle);
  let surface: HTMLDivElement;
  let visual = $state(ready);
  let visible = $state(false);
  /** Se está observando para proponer automatizaciones. */
  let observing = $state(false);
  let mic = $state(false);
  let micBadge: HTMLButtonElement | undefined = $state();
  /** Margen clicable alrededor de la insignia (px lógicos): con el avatar chico es muy pequeña. */
  const MIC_MARGIN = 4;
  /** Efecto de presencia en curso: aparece, se desvanece o ninguno. */
  let fx = $state<'appear' | 'vanish' | ''>('');
  let fxTimer: number | undefined;
  /** Efecto del tema para el movimiento en curso (aparecer, o desvanecerse). */
  let presence = $derived(fx === 'vanish' ? active.theme.vanish : active.theme.appear);
  /** Ángulos de las partículas, repartidos por igual; los pares se corren un poco para que no formen un reloj. */
  let sparks = $derived(Array.from({ length: presence.particles },
    (_, i) => i * (360 / presence.particles) + (i % 2 ? 360 / presence.particles / 4 : 0)));
  /** Dispara un efecto de presencia (visual y sonoro); el visual dura `ms` y vuelve a la nada. */
  function runFx(effect: 'appear' | 'vanish', ms: number) {
    clearTimeout(fxTimer);
    fx = effect;
    playEffectSound(effect);
    if (effect === 'appear') {
      fxTimer = window.setTimeout(() => { fx = ''; }, Math.max(ms, active.theme.appear.duration_ms + 300));
    }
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
        const regions = silhouette.map((item) => ({
          x: x + item.x * scale, y: y + item.y * scale,
          width: item.width * scale, height: item.height * scale,
        }));
        // Con el micrófono abierto, la insignia también recibe clics aunque el tema no la cubra.
        if (micBadge) {
          const box = micBadge.getBoundingClientRect();
          regions.push({
            x: box.x - MIC_MARGIN, y: box.y - MIC_MARGIN,
            width: box.width + MIC_MARGIN * 2, height: box.height + MIC_MARGIN * 2,
          });
        }
        void setHitMask(regions).catch(console.error);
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
    const stopTheme = watchTheme();
    const stopLanguage = watchLanguage();
    const stopSilhouette = $effect.root(() => {
      // Con otro personaje cambia la zona clicable: la máscara nativa se recalcula.
      $effect(() => { void silhouette; void micBadge; syncMask(); });
    });
    const stopMotion = watchReducedMotion((value) => {
      reduced = value;
      if (value) void pendulum.set(0, { instant: true });
      projection.reduced(value);
    });
    const stopChat = watchChatPhase((value) => projection.chat(value));
    const stopListening = watchListening((value) => { mic = value; projection.listening(value); });
    const stopWake = watchWake(() => projection.wake());
    // Pausas de workflow: el host solo dice si hay alguna. Se escucha antes de preguntar.
    const stopWaiting = native
      ? listen<boolean>('workflow_waiting', ({ payload }) => projection.approval(payload))
      : undefined;
    void stopWaiting?.then(async () => projection.approval((await invoke<boolean>('workflow_waiting')) === true))
      .catch(console.error);
    const stopDelegation = native
      ? listen<DelegationStage | null>('delegation_stage', ({ payload }) => projection.delegation(payload))
      : undefined;
    const stopObserving = native ? listen<boolean>('observing', ({ payload }) => { observing = payload; }) : undefined;
    const stopVanish = native ? listen('avatar_vanish', () => runFx('vanish', 900)) : undefined;
    // El resumen de la mañana: una mirada, sin abrir nada.
    const stopBriefing = native ? listen('briefing_ready', () => projection.wake()) : undefined;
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
      stopTheme();
      stopLanguage();
      stopSilhouette();
      stopMotion();
      stopListening();
      stopWake();
      void stopVanish?.then((stop) => stop());
      void stopBriefing?.then((stop) => stop());
      void stopObserving?.then((stop) => stop());
      void stopWaiting?.then((stop) => stop());
      void stopDelegation?.then((stop) => stop());
      stopSounds?.();
      stopChat();
      stopFragments();
      projection.dispose();
      dispose();
    };
  });
</script>

<svelte:head><title>{t('avatar.title')}</title></svelte:head>

<div class="surface" bind:this={surface}>
  <div class="body" data-fx={fx || undefined} data-kind={presence.kind} data-testid="avatar-body"
    style:--fx-ms="{presence.duration_ms}ms" style:--fx-color={presence.color}>
    <Character pose={visual.pose} {visible} {reduced} greeting={visual.greeting} replay={visual.replay}
      {beat} {gaze} {grip} tilt={pendulum.current} badge={visual.badge}/>
  </div>
  {#if fx}
    <div class="fx" data-fx={fx} data-kind={presence.kind} aria-hidden="true" data-testid="avatar-fx"
      style:--fx-ms="{presence.duration_ms}ms" style:--fx-color={presence.color}>
      {#if !reduced}
        {#if presence.kind === 'ring'}<span class="ring"></span>{/if}
        {#each sparks as angle (angle)}<span class="spark" style:--a="{angle}deg"></span>{/each}
      {/if}
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_static_element_interactions (native pointer surface; keyboard uses tray and shortcut) -->
  <div class="pointer-surface" onpointerdown={pointerDown} onpointermove={pointerMove}
    onpointerleave={() => projection.hover(false)} onpointerup={click} oncontextmenu={contextMenu}></div>
  {#if observing}
    <span class="observing" role="status" data-testid="avatar-observing" aria-label={t('avatar.observing')} title={t('avatar.observing')}>👁</span>
  {/if}
  {#if mic}
    <!-- Va encima de la superficie del puntero: su clic no abre el panel ni agarra al avatar. -->
    <button type="button" class="mic-badge" data-testid="avatar-mic" aria-label={t('avatar.mic.active')}
      title={t('avatar.mic.stop')} style:--mic-margin="{MIC_MARGIN}px" bind:this={micBadge} onclick={requestStopListening}>
      <svg viewBox="0 0 24 24" width="62%" height="62%" fill="none" stroke="#fff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <rect x="9" y="3" width="6" height="11" rx="3" fill="#fff"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>
      </svg>
    </button>
  {/if}
  {#if !native}
    <a class="browser-keyboard" href="./panel.html" target="boetos-panel">{t('avatar.openChat')}</a>
  {/if}
</div>

<style>
  .observing { position: absolute; left: 6%; top: 6%; font-size: .8rem; pointer-events: none; }
  :global(html), :global(body), :global(#app) { width: 100%; height: 100%; margin: 0; overflow: hidden; background: transparent; }
  .surface { position: relative; width: 100%; height: 100%; overflow: hidden; user-select: none; }
  .mic-badge { position: absolute; bottom: 12%; right: 24%; display: grid; place-items: center; box-sizing: border-box; width: max(14%, 16px); aspect-ratio: 1; padding: 0; border-radius: 50%; background: #e5233a; border: 2px solid #fff; box-shadow: 0 0 0 0 rgba(229, 35, 58, .7); animation: mic-pulse 1.4s ease-out infinite; cursor: pointer; }
  .mic-badge::before { content: ''; position: absolute; inset: calc(-2px - var(--mic-margin)); border-radius: 50%; }
  @keyframes mic-pulse { to { box-shadow: 0 0 0 10px rgba(229, 35, 58, 0); } }
  @media (prefers-reduced-motion: reduce) { .mic-badge { animation: none; } }
  .surface { container-type: size; }
  .body { position: absolute; inset: 0; }
  /* Efectos de presencia: los parametriza el tema (`data-kind`, `--fx-color`, `--fx-ms`). */
  /* Materializarse: nace brillante y desenfocado, y se asienta con un pequeño rebote. */
  .body[data-fx='appear'] { animation: materialize var(--fx-ms, .8s) cubic-bezier(.2, .9, .3, 1.25) both; }
  /* Desvanecerse: se encoge hacia el centro con un destello. */
  .body[data-fx='vanish'] { animation: dematerialize var(--fx-ms, .85s) cubic-bezier(.5, 0, .75, .4) forwards; }
  .body[data-fx][data-kind='fade'] { animation-name: fade-in; animation-timing-function: ease-out; }
  .body[data-fx='vanish'][data-kind='fade'] { animation-name: fade-out; }
  .body[data-fx][data-kind='glitch'] { animation-name: glitch-in; animation-timing-function: steps(14, end); }
  .body[data-fx='vanish'][data-kind='glitch'] { animation-name: glitch-out; }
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
  @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
  @keyframes fade-out { from { opacity: 1; } to { opacity: 0; } }
  @keyframes glitch-in {
    0% { opacity: 0; transform: translateX(-6%) skewX(12deg); filter: hue-rotate(90deg) saturate(3) drop-shadow(5px 0 0 var(--fx-color)) drop-shadow(-5px 0 0 #6ff); }
    30% { opacity: 1; transform: translateX(5%) skewX(-8deg); filter: hue-rotate(-60deg) saturate(2.4) drop-shadow(-4px 0 0 var(--fx-color)) drop-shadow(4px 0 0 #6ff); }
    60% { opacity: .6; transform: translateX(-2%); filter: hue-rotate(40deg) drop-shadow(3px 0 0 var(--fx-color)); }
    100% { opacity: 1; transform: none; filter: none; }
  }
  @keyframes glitch-out {
    0% { opacity: 1; transform: none; filter: none; }
    40% { opacity: .7; transform: translateX(6%) skewX(-10deg); filter: hue-rotate(-70deg) saturate(3) drop-shadow(5px 0 0 var(--fx-color)) drop-shadow(-5px 0 0 #6ff); }
    100% { opacity: 0; transform: translateX(-8%) skewX(14deg); filter: hue-rotate(90deg) saturate(3) drop-shadow(-6px 0 0 var(--fx-color)); }
  }
  /* Interferencia: dos barras de color que cruzan al personaje mientras se (des)compone. */
  .fx[data-kind='glitch']::before, .fx[data-kind='glitch']::after { content: ''; position: absolute; left: 12%; right: 12%; height: 6%; background: var(--fx-color); mix-blend-mode: screen; opacity: 0; box-shadow: 0 0 10px var(--fx-color); }
  .fx[data-kind='glitch']::before { top: 30%; animation: glitch-bar var(--fx-ms, .9s) steps(9, end) both; }
  .fx[data-kind='glitch']::after { top: 58%; animation: glitch-bar var(--fx-ms, .9s) steps(7, end) .08s both reverse; }
  @keyframes glitch-bar {
    0% { opacity: 0; transform: translateX(-18%) scaleX(.4); }
    15% { opacity: .85; transform: translateX(14%) scaleX(1); }
    35% { opacity: 0; }
    55% { opacity: .7; transform: translateX(-10%) scaleX(1.1); }
    75% { opacity: 0; }
    100% { opacity: 0; }
  }
  .fx { position: absolute; inset: 0; pointer-events: none; }
  .ring { position: absolute; left: 50%; top: 52%; width: 52cqw; aspect-ratio: 1; margin: -26cqw 0 0 -26cqw; border-radius: 50%; border: 3px solid var(--fx-color, #a6fff2); box-shadow: 0 0 14px var(--fx-color, #53e0d0), inset 0 0 14px var(--fx-color, #53e0d0); opacity: 0; }
  .fx[data-fx='appear'] .ring { animation: ring-out var(--fx-ms, .8s) ease-out .1s both; }
  .fx[data-fx='vanish'] .ring { animation: ring-in var(--fx-ms, .8s) ease-in both; }
  @keyframes ring-out { 0% { transform: scale(.3); opacity: .9; } 100% { transform: scale(1.5); opacity: 0; } }
  @keyframes ring-in { 0% { transform: scale(1.5); opacity: 0; } 30% { opacity: .9; } 100% { transform: scale(.2); opacity: 0; } }
  .spark { position: absolute; left: 50%; top: 52%; width: 5cqw; aspect-ratio: 1; margin: -2.5cqw 0 0 -2.5cqw; border-radius: 50%; background: #e9fffb; box-shadow: 0 0 8px 2px var(--fx-color, #53e0d0); opacity: 0; transform: rotate(var(--a)) translateX(var(--from)); }
  .fx[data-fx='appear'] .spark { --from: 36cqw; --to: 4cqw; animation: spark-move var(--fx-ms, .75s) ease-out both; }
  .fx[data-fx='vanish'] .spark { --from: 4cqw; --to: 36cqw; animation: spark-move var(--fx-ms, .8s) ease-out both; }
  @keyframes spark-move { 0% { opacity: 0; transform: rotate(var(--a)) translateX(var(--from)) scale(.4); } 25% { opacity: 1; } 100% { opacity: 0; transform: rotate(var(--a)) translateX(var(--to)) scale(1); } }
  /* Estallido: las chispas salen (o entran) desde más lejos y más grandes, sin anillo. */
  .fx[data-kind='burst'] .spark { width: 7cqw; margin: -3.5cqw 0 0 -3.5cqw; background: var(--fx-color, #e9fffb); }
  .fx[data-kind='burst'][data-fx='appear'] .spark { --from: 6cqw; --to: 46cqw; }
  .fx[data-kind='burst'][data-fx='vanish'] .spark { --from: 46cqw; --to: 4cqw; }
  /* Burbujas: esferas translúcidas que suben y se abren alrededor del personaje. */
  .fx[data-kind='bubbles'] .spark { width: 8cqw; margin: -4cqw 0 0 -4cqw; background: radial-gradient(circle at 32% 30%, #fff9, color-mix(in srgb, var(--fx-color, #cfe) 35%, transparent)); border: 1.5px solid var(--fx-color, #cfe); box-shadow: none; transform: none; translate: 0 0; }
  .fx[data-kind='bubbles'][data-fx='appear'] .spark { animation: bubble-up var(--fx-ms, .9s) ease-out both; }
  .fx[data-kind='bubbles'][data-fx='vanish'] .spark { animation: bubble-up var(--fx-ms, .9s) ease-in reverse both; }
  @keyframes bubble-up {
    0% { opacity: 0; scale: .3; translate: 0 6cqw; }
    30% { opacity: .95; }
    100% { opacity: 0; scale: 1.1; translate: calc(cos(var(--a)) * 34cqw) calc(sin(var(--a)) * 30cqw - 16cqw); }
  }
  @media (prefers-reduced-motion: reduce) {
    .body[data-fx], .body[data-fx][data-kind] { animation-duration: .2s; }
    .fx::before, .fx::after { animation: none !important; opacity: 0 !important; }
  }  .pointer-surface { position: absolute; inset: 0; touch-action: none; }
  .browser-keyboard { position: absolute; top: 8px; left: 8px; padding: 8px; color: #edfaf8; background: #10252f; }
  .browser-keyboard:not(:focus) { clip-path: inset(50%); width: 1px; height: 1px; overflow: hidden; }
</style>

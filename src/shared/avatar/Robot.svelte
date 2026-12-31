<script lang="ts">
  import { onDestroy } from 'svelte';
  import { ease, duration, motionStyle } from '../motion';
  import type { AnimationId } from './catalog';
  import { t } from '../i18n.svelte';
  import { animatePose } from './svg-motion';
  import Props from './RobotProps.svelte';

  let {
    pose: requestedPose = 'ready', visible = true, reduced = false, replay = 0, greeting = false,
    beat = 0, tilt = 0, grip, gaze = { x: 0, y: 0 }, badge = false,
  }: {
    pose?: AnimationId;
    visible?: boolean;
    reduced?: boolean;
    replay?: number;
    greeting?: boolean;
    beat?: number;
    tilt?: number;
    grip?: { x: number; y: number };
    gaze?: { x: number; y: number };
    badge?: boolean;
  } = $props();

  const uid = $props.id();
  const gel = `${uid}-gel`;
  const shell = `${uid}-shell`;
  const screen = `${uid}-screen`;
  const shadow = `${uid}-shadow`;
  const noReducedPose = new Set<AnimationId>(['look', 'tap', 'falling', 'landing']);
  let pose = $derived(reduced && noReducedPose.has(requestedPose) ? 'ready' :
    reduced && requestedPose === 'grabbed' ? 'held' : requestedPose);
  let svg: SVGSVGElement;
  let stop = () => {};
  let typing: Animation | undefined;
  let eyes = $derived(
    pose === 'standby' ? 'sleep' :
    pose === 'success' || pose === 'success_soft' || pose === 'landing' ? 'happy' :
    ['grabbed', 'held', 'dragged', 'falling', 'tap', 'warning', 'listening', 'approval'].includes(pose) ? 'wide' :
    pose === 'error' ? 'sad' :
    ['thinking', 'analyzing', 'executing', 'tooling'].includes(pose) ? 'focus' : 'neutral',
  );

  $effect(() => {
    // A replay token restarts the selected pose without remounting the drawing.
    const options = { pose, visible, reduced, greeting, replay };
    const before = svg.querySelector('.body-rig');
    const from = before && getComputedStyle(before).transform;
    stop();
    if (options.visible && !options.reduced) {
      stop = animatePose(svg, options.pose, options.greeting, from ?? 'none');
    }
  });

  $effect(() => {
    typing?.cancel();
    if (pose === 'executing' && beat > 0 && visible && !reduced) {
      typing = svg.querySelector('.typing')?.animate([
        { transform: 'translateY(0)' },
        { transform: 'translateY(4px)' },
        { transform: 'translateY(0)' },
      ], { duration: duration.base, easing: ease.out });
    }
    return () => typing?.cancel();
  });

  onDestroy(() => stop());
</script>

<svg bind:this={svg} viewBox="0 0 200 200" role="img" aria-label={t(`avatar.pose.${pose}.label`)}
  data-pose={pose} data-motion={visible && !reduced} style={motionStyle}>
  <defs>
    <linearGradient id={gel} x1="0" x2="0.85" y1="0" y2="1" gradientUnits="objectBoundingBox">
      <stop stop-color="#d5fff7"/>
      <stop offset=".28" stop-color="#63e2dd"/>
      <stop offset=".7" stop-color="#259db9"/>
      <stop offset="1" stop-color="#104c7d"/>
    </linearGradient>
    <linearGradient id={shell} x1="0" x2=".7" y1="0" y2="1">
      <stop stop-color="#75f2dc"/>
      <stop offset=".23" stop-color="#26b9c4"/>
      <stop offset="1" stop-color="#15547c"/>
    </linearGradient>
    <linearGradient id={screen} x1="0" x2=".3" y1="0" y2="1">
      <stop stop-color="#14445a"/>
      <stop offset="1" stop-color="#091d33"/>
    </linearGradient>
    <radialGradient id={shadow}>
      <stop stop-color="#081b2e" stop-opacity=".55"/>
      <stop offset="1" stop-color="#081b2e" stop-opacity="0"/>
    </radialGradient>
  </defs>

  <ellipse cx="100" cy="177" rx="59" ry="9" fill="url(#{shadow})"/>
  <g class="swing" style:transform-origin={grip ? `${grip.x}px ${grip.y}px` : '100px 49px'}
    style:transform={`rotate(${visible && !reduced ? tilt : 0}deg)`}>
    <g class="body-rig">
      <g class="feet" fill="url(#{shell})" stroke="#163f5c" stroke-width="2.5">
        <path d="M75 145c-10 1-18 8-18 19 0 8 7 12 17 12 9 0 16-4 17-11l-1-17Z"/>
        <path d="M125 145c10 1 18 8 18 19 0 8-7 12-17 12-9 0-16-4-17-11l1-17Z"/>
        <path d="M63 168c7 4 16 4 23-1m28 0c7 5 17 5 23 1" fill="none" stroke="#8cf4ed" opacity=".65"/>
      </g>
      <g class="torso">
        <path d="M61 108Q63 98 78 95h44q15 3 17 13l-4 24c-3 19-14 30-35 30s-32-11-35-30Z" fill="url(#{gel})" stroke="#153f60" stroke-width="2.5"/>
        <path d="M74 122q5 23 16 28m36-28q-5 23-16 28M81 154q19 8 38 0" fill="none" stroke="#c9fff8" opacity=".7" stroke-linecap="round"/>
        <path d="M72 125h10l6 6m40-6h-10l-6 6m-32 12h9m22 0h9" stroke="#a3fff1" fill="none" opacity=".72"/>
        <rect x="89" y="126" width="22" height="20" rx="5" fill="#164f71" stroke="#86f3f1" stroke-width="1.5"/>
        <rect x="93" y="130" width="14" height="12" rx="2" fill="#a0fff0"/>
        <circle cx="100" cy="136" r="2.5" fill="#efffff"/>
      </g>
      <g class="typing">
        <g class="arm left-arm">
          <path d="M66 108c-13-7-25 7-30 20l-5 12c-3 8 0 15 7 16 7 2 12-3 15-10l8-15c10-5 14-17 5-23Z"
            fill="url(#{gel})" stroke="#163f5c" stroke-width="2.5"/>
          <path d="M40 143q7 0 12 5m-4-25q5-8 11-9" stroke="#cefff7" fill="none" stroke-linecap="round" opacity=".8"/>
        </g>
        <g class="arm right-arm">
          <path d="M134 108c13-7 25 7 30 20l5 12c3 8 0 15-7 16-7 2-12-3-15-10l-8-15c-10-5-14-17-5-23Z"
            fill="url(#{gel})" stroke="#163f5c" stroke-width="2.5"/>
          <path d="M160 143q-7 0-12 5m4-25q-5-8-11-9" stroke="#cefff7" fill="none" stroke-linecap="round" opacity=".8"/>
          {#if pose === 'success' || pose === 'success_soft'}
            <path d="M159 145q7-12 12-8 3 3-2 13l-6 4Z" fill="url(#{gel})" stroke="#163f5c" stroke-width="2"/>
          {/if}
        </g>
      </g>
      <g class="head">
        <path d="m64 51-9-20m78 21 10-25" stroke="#164661" stroke-width="4.5" stroke-linecap="round"/>
        <path d="m64 50-9-20m78 20 10-24" stroke="#8dece8" stroke-width="1.5" stroke-linecap="round"/>
        <g fill="url(#{gel})" stroke="#1a566e" stroke-width="2">
          <circle cx="54" cy="27" r="6"/>
          <circle cx="144" cy="23" r="7"/>
        </g>
        <path d="M43 58c6-18 25-25 57-25s51 7 57 25l4 22c0 23-17 35-61 35S39 103 39 80Z"
          fill="url(#{gel})" stroke="#194766" stroke-width="3"/>
        <path d="M56 52c10-11 27-14 39-14 7 0 8 6 2 7-18 1-29 5-35 10-6 4-11 2-6-3Z" fill="#e2fff8" opacity=".89"/>
        <circle cx="107" cy="41" r="2.3" fill="#e5fff8"/>
        <path d="M145 55q12 8 12 26 0 18-15 24" fill="none" stroke="#b6fff0" stroke-width="2" opacity=".85"/>
        <ellipse cx="40" cy="80" rx="10" ry="17" fill="url(#{shell})" stroke="#143b58" stroke-width="2.5"/>
        <ellipse cx="160" cy="80" rx="10" ry="17" fill="url(#{shell})" stroke="#143b58" stroke-width="2.5"/>
        <ellipse cx="40" cy="80" rx="4" ry="9" fill="#9cf9ec"/>
        <ellipse cx="160" cy="80" rx="4" ry="9" fill="#9cf9ec"/>
        <path d="M55 67q4-14 45-14t45 14l3 14q2 23-48 23T52 81Z" fill="url(#{screen})" stroke="#146485" stroke-width="3"/>
        <path d="M61 69q7-11 31-11" fill="none" stroke="#c5fcf8" opacity=".35" stroke-width="2.4" stroke-linecap="round"/>
        <g class="face" style:transform={pose === 'look' && !reduced ? `translate(${gaze.x}px, ${gaze.y}px)` : undefined}
          fill="none" stroke="#a3fff4" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round">
          <g class="eyes">
            {#if eyes === 'sleep'}
              <path d="M72 80h13m30 0h13"/>
            {:else if eyes === 'happy'}
              <path d="M71 79q8-14 16 0m26 0q8-14 16 0"/>
            {:else if eyes === 'focus'}
              <path d="m72 74 13 3v5m43-8-13 3v5"/>
            {:else if eyes === 'sad'}
              <path d="M71 81q7-8 15-5m28 0q8-3 15 5"/>
            {:else}
              <ellipse cx="79" cy={eyes === 'wide' ? 77 : 76} rx={eyes === 'wide' ? 5.5 : 4.5} ry="7" fill="#a3fff4" stroke="none"/>
              <ellipse cx="121" cy={eyes === 'wide' ? 77 : 76} rx={eyes === 'wide' ? 5.5 : 4.5} ry="7" fill="#a3fff4" stroke="none"/>
            {/if}
          </g>
          {#if eyes === 'wide'}
            <ellipse cx="100" cy="90" rx="4" ry="4"/>
          {:else if eyes === 'sad'}
            <path d="M94 93q6-8 12 0"/>
          {:else if eyes === 'sleep' || eyes === 'focus'}
            <path d="M96 91h8"/>
          {:else}
            <path d="M92 87q8 11 16 0"/>
          {/if}
        </g>
      </g>
      <Props {pose} {badge}/>
    </g>
  </g>
</svg>

<style>
  svg { width: 100%; height: 100%; display: block; overflow: visible; --prop: #a6fff2; }
  .swing { transform-box: view-box; }
  .body-rig { transform-origin: 100px 170px; }
  .left-arm { transform-origin: 62px 117px; }
  .right-arm { transform-origin: 138px 117px; }
  .head { transform-origin: 100px 100px; }
  .eyes { transform-origin: 100px 78px; }
  svg[data-motion='true'] :is(.arm, .head, .face) { transition: transform var(--motion-fast) var(--motion-out); }
  svg[data-pose='thinking'] .left-arm { transform: rotate(-84deg) translate(3px, -5px); }
  svg[data-pose='thinking'] .head { transform: rotate(5deg); }
  svg[data-pose='analyzing'] .left-arm, svg[data-pose='executing'] .left-arm { transform: rotate(-45deg); }
  svg[data-pose='analyzing'] .right-arm, svg[data-pose='executing'] .right-arm { transform: rotate(45deg); }
  svg:is([data-pose='success'], [data-pose='success_soft'], [data-pose='stopping']) .right-arm { transform: rotate(-100deg); }
  svg:is([data-pose='held'], [data-pose='grabbed'], [data-pose='falling']) .left-arm { transform: rotate(125deg); }
  svg:is([data-pose='held'], [data-pose='grabbed'], [data-pose='falling']) .right-arm { transform: rotate(-125deg); }
  svg[data-pose='approval'] .right-arm { transform: rotate(-100deg); }
  svg[data-pose='dragged'] .body-rig { transform: rotate(-7deg); }
  svg[data-pose='held'] .body-rig { transform: translateY(-5px); }
  svg:is([data-pose='standby'], [data-pose='error']) .head { transform: translateY(4px); }
  svg[data-pose='warning'] .head { transform: rotate(-8deg); }
</style>

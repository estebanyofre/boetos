<script lang="ts">
  import type { AnimationId } from './catalog';

  let { pose, badge }: { pose: AnimationId; badge: boolean } = $props();
</script>

<g class="prop" fill="none" stroke="var(--prop)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
  {#if pose === 'thinking'}
    <g transform="translate(168 34)">
      <path d="M-1 12h6m-7-3h8l1-6c8-7 3-17-5-17S-10-4-4 2Z" fill="#183c59"/>
      <path d="M0 8V0l-2-4m4 4 2-4M2-19v-3m13 7 3-2m-29 2-3-2"/>
    </g>
    <g transform="translate(179 59)">
      <g class="gear">
        <path d="m-2-10 4 0 1 3 3 1 3-1 2 4-3 2v3l2 2-2 4-3-1-2 1-1 3h-4l-1-3-3-1-3 1-2-4 3-2v-3l-2-2 2-4 3 1 2-1Z" fill="#183c59"/>
        <circle r="3"/>
      </g>
    </g>
  {:else if pose === 'success'}
    <g class="stars" fill="#e8fff8">
      <path d="m169 43 3 9 10 3-10 3-3 9-3-9-10-3 10-3Z"/>
      <path d="m25 105 2 6 7 2-7 2-2 7-2-7-7-2 7-2Z"/>
    </g>
  {:else if pose === 'standby'}
    <g class="sleep" fill="#a6fff2" stroke="#183c59" stroke-width="1" font-family="sans-serif" font-weight="800">
      <text x="158" y="41" font-size="14">z</text>
      <text x="172" y="31" font-size="18">z</text>
      <text x="183" y="20" font-size="21">z</text>
    </g>
  {:else if pose === 'tooling'}
    <g transform="translate(166 40)">
      <path d="M-9 14 4 1a8 8 0 0 1 11-9l-5 5 2 4 4 2 5-5a8 8 0 0 1-9 11L-3 21a3 3 0 0 1-6-7Z" fill="#183c59"/>
    </g>
    <g transform="translate(179 70)">
      <g class="gear">
        <path d="m-2-10 4 0 1 3 3 1 3-1 2 4-3 2v3l2 2-2 4-3-1-2 1-1 3h-4l-1-3-3-1-3 1-2-4 3-2v-3l-2-2 2-4 3 1 2-1Z" fill="#183c59"/>
        <circle r="3"/>
      </g>
    </g>
  {:else if pose === 'approval'}
    <g transform="translate(174 46)">
      <path d="M0-13 11-9v8c0 7-5 12-11 14-6-2-11-7-11-14v-8Z" fill="#183c59"/>
      <path d="m-5 0 4 4 7-8"/>
    </g>
  {:else if pose === 'listening'}
    <g class="waves">
      <path d="M170 62q10 14 0 28"/>
      <path d="M180 54q16 22 0 44" opacity=".65"/>
      <path d="M30 62q-10 14 0 28"/>
      <path d="M20 54q-16 22 0 44" opacity=".65"/>
    </g>
  {:else if pose === 'stopping'}
    <g class="clock">
      <circle cx="169" cy="53" r="12" fill="#183c59"/>
      <path d="M169 46v8l4 2"/>
    </g>
  {:else if pose === 'landing'}
    <g class="dust">
      <circle cx="38" cy="164" r="3"/><circle cx="26" cy="157" r="2"/><circle cx="46" cy="174" r="2"/>
      <circle cx="162" cy="164" r="3"/><circle cx="174" cy="157" r="2"/><circle cx="154" cy="174" r="2"/>
    </g>
  {/if}
</g>

{#if badge || pose === 'error' || pose === 'warning' || pose === 'success_soft'}
  <g class="notice" fill="#17364b" stroke="#ffe190" stroke-width="2" stroke-linecap="round">
    <circle cx="152" cy="96" r="12"/>
    {#if pose === 'error'}
      <path d="m148 92 8 8m0-8-8 8"/>
    {:else if pose === 'warning'}
      <path d="M148 92c1-5 9-4 8 0-1 3-4 2-4 5m0 4v.1" fill="none"/>
    {:else}
      <path d="M152 90v7m0 4v.1"/>
    {/if}
  </g>
{/if}

<style>
  .gear { transform-origin: 0 0; }
  .clock { transform-origin: 169px 53px; }
  .stars { transform-origin: 100px 90px; }
  .dust { transform-origin: 100px 174px; }
</style>

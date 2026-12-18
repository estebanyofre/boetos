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
  {:else if pose === 'analyzing'}
    <g class="hologram">
      <path d="M50 116h100l-7 39H57Z" fill="#113e56" fill-opacity=".92"/>
      <path d="M63 143h32m-30-5 6-7 7 3 9-11 6 7"/>
      <path d="M103 143v-8m8 8v-13m8 13v-18m8 18v-12m8 12v-20" opacity=".8"/>
      <path class="scan" d="M57 128h86" opacity=".45"/>
    </g>
  {:else if pose === 'executing'}
    <g class="hologram">
      <path d="M61 127h78l17 23H44Z" fill="#113e56" fill-opacity=".93"/>
      <path d="M65 134h4m7 0h4m7 0h4m7 0h4m7 0h4m7 0h4m7 0h4M59 141h4m7 0h4m7 0h37m7 0h4m7 0h4"/>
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

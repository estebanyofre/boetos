<script lang="ts">
  import Btn from '../shared/Btn.svelte';
  import Character from '../shared/avatar/Character.svelte';
  import { animation, animationIds, type AnimationId } from '../shared/avatar/catalog';
  import { t } from '../shared/i18n.svelte';

  let { visible, reduced }: { visible: boolean; reduced: boolean } = $props();
  let selected = $state<AnimationId>('ready');
  let staticPose = $state(false);
  let paused = $state(false);
  let background = $state('dark');
  let scale = $state(1);
  let replay = $state(0);
  let beat = $state(0);
  let gaze = $state({ x: 0, y: 0 });
  let item = $derived(animation(selected));
  let playing = $derived(!paused && visible && !reduced && !staticPose);

  function start() {
    paused = false;
    replay++;
    if (selected === 'executing') beat++;
  }

  function look(event: PointerEvent & { currentTarget: HTMLDivElement }) {
    if (selected !== 'look' || !playing) return;
    const box = event.currentTarget.getBoundingClientRect();
    gaze = {
      x: Math.max(-7, Math.min(7, (event.clientX - box.left - box.width / 2) / 10)),
      y: Math.max(-5, Math.min(5, (event.clientY - box.top - box.height / 2) / 15)),
    };
  }

  $effect(() => {
    if (selected !== 'executing' || !playing) return;
    const timer = setInterval(() => beat++, 540);
    return () => clearInterval(timer);
  });
</script>

<div class="gallery-layout">
  <div class="exhibit">
    <div class="stage" data-background={background} data-playing={playing}>
      <span class="stage-caption">{t('gallery.caption', { bg: background === 'dark' ? t('gallery.background.dark') : t('gallery.background.light'), n: scale * 100 })}</span>
      <!-- svelte-ignore a11y_no_static_element_interactions (pointer previews the decorative gaze) -->
      <div class="exhibit-robot" class:sway={selected === 'held' && playing}
        style:--drawing-size={`${136 * scale}px`} onpointermove={look} onpointerleave={() => gaze = { x: 0, y: 0 }}>
        <Character pose={selected} visible={playing} reduced={reduced || staticPose} {replay} greeting {beat} {gaze}/>
      </div>
    </div>
    <div class="preview-actions">
      <Btn icon="play" label={t('gallery.play')} variant="solid" onclick={start} disabled={staticPose || reduced} />
      <Btn icon="pause" label={t('gallery.pause')} variant="outline" onclick={() => paused = true} disabled={!playing} />
      <label class="check-label"><input type="checkbox" bind:checked={staticPose}/> {t('gallery.still')}</label>
    </div>
    {#if reduced}
      <p class="note">{t('gallery.reducedNote')}</p>
    {/if}
  </div>
  <div class="specification">
    <div class="preview-selects">
      <label for="gallery-animation">{t('gallery.animation')}</label>
      <select id="gallery-animation" bind:value={selected}>
        {#each animationIds as id (id)}
          <option value={id}>{t(`avatar.pose.${id}.label`)}</option>
        {/each}
      </select>
      <div class="preview-variants">
        <label>{t('gallery.background')}
          <select bind:value={background}>
            <option value="dark">{t('gallery.background.dark')}</option>
            <option value="light">{t('gallery.background.light')}</option>
          </select>
        </label>
        <label>{t('gallery.scale')}
          <select bind:value={scale}>
            <option value={1}>100 %</option>
            <option value={1.5}>150 %</option>
            <option value={2}>200 %</option>
          </select>
        </label>
      </div>
    </div>
    <div class="animation-details">
      <code>{selected}</code>
      <h2>{t(`avatar.pose.${selected}.label`)}</h2>
      <p>{t(`avatar.pose.${selected}.description`)}</p>
      <dl>
        <div><dt>{t('gallery.trigger')}</dt><dd>{t(`avatar.pose.${selected}.trigger`)}</dd></div>
        <div><dt>{t('gallery.segments')}</dt><dd>{t(`avatar.pose.${selected}.segments`)}</dd></div>
        <div><dt>{t('gallery.reducedMotion')}</dt><dd>{t(`avatar.pose.${selected}.reduced`)}</dd></div>
        {#if item.fallback}<div><dt>{t('gallery.fallback')}</dt><dd><code>{item.fallback}</code></dd></div>{/if}
      </dl>
    </div>
  </div>
</div>

<style>
  .gallery-layout { display: grid; grid-template-columns: minmax(0, 1.2fr) minmax(170px, 1fr); gap: 24px; align-items: start; }
  .stage {
    min-height: 292px; display: grid; place-items: center; position: relative; isolation: isolate;
    overflow: hidden; border-radius: 12px; color: #acc5d2; background-color: #0a141d;
    background-image: radial-gradient(#34505b 1px, transparent 1px);
    background-size: 16px 16px;
  }
  .stage[data-background='light'] {
    background-color: #eaf6f2; background-image: radial-gradient(#bacfd4 1px, transparent 1px);
    color: #264650;
  }
  .stage-caption { position: absolute; top: 12px; left: 13px; font-size: .74rem; }
  .exhibit-robot { width: min(100%, var(--drawing-size)); aspect-ratio: 1; }
  .exhibit-robot.sway { transform-origin: 50% 30%; animation: sway 2400ms ease-in-out infinite; }
  @keyframes sway { 0%, 100% { transform: rotate(-7deg); } 50% { transform: rotate(7deg); } }
  .preview-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
  .preview-selects { display: grid; gap: 7px; }
  .preview-variants { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; margin-top: 6px; }
  .preview-variants select { display: block; margin-top: 6px; }
  .animation-details { border-top: 1px solid var(--line); padding-top: 18px; margin-top: 18px; }
  .animation-details h2 { margin: 4px 0 7px; font-size: 1.23rem; }
  .animation-details p { margin: 0 0 16px; color: var(--muted); }
  .animation-details code { color: var(--aqua); }
  dl { margin: 0; display: grid; gap: 8px; font-size: .84rem; }
  dt { color: var(--muted); }
  dd { margin: 0; }
  @media (max-width: 590px) {
    .gallery-layout { grid-template-columns: 1fr; }
    .specification { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
    .animation-details { border: 0; padding-top: 0; margin-top: 0; }
  }
  @media (max-width: 410px) { .specification { grid-template-columns: 1fr; } }
</style>

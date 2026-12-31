<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';
  import type { Attachments } from './attachments.svelte';

  /** Vista previa de lo que se va a enviar, con sus avisos. */
  let { attachments }: { attachments: Attachments } = $props();
</script>

{#if attachments.items.length}
  <ul class="strip" data-testid="panel:attachments" aria-label={t('images.attached')}>
    {#each attachments.items as item, index (item)}
      <li>
        <img src={item.url} alt={t('images.preview', { n: index + 1 })} />
        <button type="button" class="icon-btn mini" title={t('images.remove', { n: index + 1 })}
          aria-label={t('images.remove', { n: index + 1 })} onclick={() => attachments.remove(index)}><Icon name="close" size={14} /></button>
      </li>
    {/each}
  </ul>
  {#if attachments.vision !== 'yes'}
    <p class="note" role="alert" data-testid="panel:vision">{t(attachments.vision === 'no' ? 'images.noVision' : 'images.unknownVision')}</p>
  {/if}
{/if}
{#if attachments.error}<p class="note" role="alert">{t(`images.${attachments.error}`)}</p>{/if}

<style>
  .strip { display: flex; flex-wrap: wrap; gap: 8px; margin: 0; padding: 0 14px 6px; list-style: none; }
  li { position: relative; }
  img { display: block; width: 72px; height: 72px; object-fit: cover; border: 1px solid var(--line); border-radius: 8px; }
  li button { position: absolute; inset-block-start: 2px; inset-inline-end: 2px; background: var(--raised); }
  .note { margin: 4px 14px; color: var(--muted); font-size: .8rem; }
</style>

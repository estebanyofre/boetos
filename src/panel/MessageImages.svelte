<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { ImageRef } from '../shared/questions';

  /**
   * Las imágenes de un mensaje. `onagain` la vuelve a adjuntar: es la forma de citarla, porque
   * al modelo solo se le mandan las del último mensaje.
   */
  let { conversationId, images, onagain }: {
    conversationId: string;
    images: ImageRef[];
    onagain?: (image: Blob) => void;
  } = $props();

  const load = (image: ImageRef) =>
    invoke<string | null>('get_chat_image', { conversationId, id: image.id, mime: image.mime });

  async function again(url: string) {
    onagain?.(await (await fetch(url)).blob());
  }
</script>

<div class="images">
  {#each images as image, index (image.id)}
    {#await load(image) then url}
      {#if url}
        <figure>
          <img src={url} alt={t('images.preview', { n: index + 1 })} data-testid="panel:message-image" />
          {#if onagain}<button type="button" class="reply-version" onclick={() => again(url)}>{t('images.again')}</button>{/if}
        </figure>
      {:else}
        <p class="gone">{t('images.gone')}</p>
      {/if}
    {:catch}
      <p class="gone">{t('images.gone')}</p>
    {/await}
  {/each}
</div>

<style>
  .images { display: flex; flex-wrap: wrap; gap: 8px; justify-content: flex-end; }
  figure { margin: 0; display: grid; gap: 2px; justify-items: end; }
  img { max-width: 220px; max-height: 160px; border: 1px solid var(--line); border-radius: 8px; }
  .gone { margin: 0; color: var(--muted); font-size: .8rem; }
</style>

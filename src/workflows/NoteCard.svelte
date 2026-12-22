<script lang="ts">
  import { ed, mutate } from './editor.svelte';
  import { patchNote } from './edit';
  import { t } from '../shared/i18n.svelte';

  /** Nota adhesiva del lienzo (vive en `ui`, no en el contenido del workflow). */
  let { data }: { data: { noteId: string; text: string; editable: boolean } } = $props();
</script>

<div class="wf-note" data-testid="wf:note:{data.noteId}">
  {#if data.editable && ed.on}
    <textarea rows="3" aria-label={t('wf.note')} value={data.text} class="nodrag nowheel"
      onchange={(event) => mutate((d) => patchNote(d, data.noteId, { text: event.currentTarget.value }))}></textarea>
  {:else}
    <p>{data.text}</p>
  {/if}
</div>

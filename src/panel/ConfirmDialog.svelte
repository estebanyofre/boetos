<script lang="ts">
  import Btn from '../shared/Btn.svelte';
  import { t } from '../shared/i18n.svelte';
  import { answerConfirm, confirmState } from './confirm.svelte';

  /** Ventana modal única de «¿Estás seguro?»; se monta una vez en el panel. */
  let dialog: HTMLDialogElement;

  $effect(() => {
    if (confirmState.open && !dialog.open) dialog.showModal();
    else if (!confirmState.open && dialog.open) dialog.close();
  });
</script>

<dialog bind:this={dialog} aria-labelledby="confirm-question" aria-describedby="confirm-note" data-testid="confirm" oncancel={(event) => { event.preventDefault(); answerConfirm(false); }}>
  <h1 id="confirm-question">{t('confirm.title')}</h1>
  <p id="confirm-note" data-testid="confirm-message">{confirmState.message}</p>
  <div class="row">
    <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" data-testid="confirm-no" onclick={() => answerConfirm(false)} />
    <Btn icon={confirmState.label ? 'refresh' : 'trash'} label={confirmState.label ?? t('profiles.delete')}
      variant={confirmState.label ? 'outline' : 'danger'} type="button" data-testid="confirm-yes" onclick={() => answerConfirm(true)} />
  </div>
</dialog>

<style>
  dialog { width: min(440px, 92vw); padding: 20px; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 12px; overflow-wrap: anywhere; }
  dialog:modal { overscroll-behavior: contain; }
  dialog::backdrop { background: #061017cf; overflow: hidden; overscroll-behavior: contain; }
  h1 { margin: 0 0 12px; font-size: 1.2rem; }
  p { margin: 0; }
  .row { display: flex; gap: 10px; justify-content: flex-end; margin-top: 18px; }
</style>

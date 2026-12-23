<script lang="ts">
  import { onMount, type Snippet } from 'svelte';

  /**
   * Ventana modal: atrapa el foco, cierra con Escape (`onclose`) y, al cerrarse, devuelve el foco a
   * donde estaba. `alert` la anuncia como una decisión que hay que tomar.
   */
  let { label, onclose, alert = false, children }: {
    label: string;
    onclose: () => void;
    alert?: boolean;
    children: Snippet;
  } = $props();
  let dialog: HTMLDialogElement;

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    dialog.showModal();
    return () => {
      if (before?.isConnected) before.focus();
    };
  });
</script>

<dialog bind:this={dialog} class="wf-modal" role={alert ? 'alertdialog' : undefined} aria-label={label}
  oncancel={(event) => { event.preventDefault(); onclose(); }}>
  {@render children()}
</dialog>

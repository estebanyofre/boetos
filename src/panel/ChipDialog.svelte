<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon, { type IconName } from '../shared/Icon.svelte';
  import { t } from '../shared/i18n.svelte';

  /**
   * Botón de la barra de abajo del chat que abre una ventana con sus opciones, para no ocupar la
   * conversación. `label` es lo que se lee en el botón, `title` encabeza la ventana y `help` dice
   * en una o dos frases para qué sirve. `lit` resalta el botón mientras hay algo en curso.
   * Con `focus`, al abrir el foco va a ese selector en vez de al botón de cerrar.
   */
  let { icon, label, title, help, testid, lit = false, focus, onopen, children }: {
    icon: IconName;
    label: string;
    title: string;
    help: string;
    testid: string;
    lit?: boolean;
    focus?: string;
    onopen?: () => void;
    children: Snippet;
  } = $props();

  const id = $props.id();
  let dialog: HTMLDialogElement;

  async function open() {
    dialog.showModal();
    onopen?.();
    await tick();
    if (focus) dialog.querySelector<HTMLElement>(focus)?.focus();
  }

  /** WebView sin `closedby`: un clic en el fondo también cierra. */
  function outside(event: MouseEvent) {
    if ('closedBy' in HTMLDialogElement.prototype || event.target !== dialog) return;
    const box = dialog.getBoundingClientRect();
    const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
    if (!inside) dialog.close();
  }
</script>

<button type="button" class={['chip', { lit }]} title={help} aria-haspopup="dialog" data-testid={testid} onclick={open}>
  <Icon name={icon} size={13} /><span>{label}</span>
</button>

<dialog bind:this={dialog} closedby="any" aria-labelledby="{id}-title" aria-describedby="{id}-help"
  data-testid="{testid}-dialog" onclick={outside}>
  <header>
    <h1 id="{id}-title">{title}</h1>
    <Btn icon="close" label={t('wf.close')} type="button" data-testid="{testid}-close" onclick={() => dialog.close()} />
  </header>
  <p id="{id}-help" class="help">{help}</p>
  {@render children()}
</dialog>

<style>
  .chip { flex: none; display: inline-flex; align-items: center; gap: 4px; max-width: 100%; padding: 4px 10px 4px 8px; font-size: .78rem; color: var(--ink); background: var(--field); border: 1px solid var(--line); border-radius: 999px; }
  .chip :global(svg) { color: var(--muted); }
  .chip:hover { background: var(--hover); }
  .chip.lit, .chip.lit :global(svg) { color: var(--aqua); }
  .chip.lit { border-color: var(--aqua); }
  dialog {
    width: min(480px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 16px 20px 20px; overflow-y: auto;
    color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: 12px; overflow-wrap: anywhere;
    opacity: 0; transition-property: opacity, transform, display, overlay; transition-duration: var(--motion-fast);
    transition-timing-function: var(--motion-out); transition-behavior: allow-discrete;
  }
  dialog[open] { opacity: 1; }
  @starting-style { dialog[open] { opacity: 0; } }
  @media (prefers-reduced-motion: no-preference) {
    dialog { transform: translateY(8px); }
    dialog[open] { transform: none; }
    @starting-style { dialog[open] { transform: translateY(8px); } }
  }
  dialog:modal { overscroll-behavior: contain; }
  dialog::backdrop { background: #061017cf; overflow: hidden; overscroll-behavior: contain; }
  header { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  h1 { font-size: 1.1rem; }
  .help { margin: 4px 0 16px; font-size: .86rem; color: var(--muted); }
</style>

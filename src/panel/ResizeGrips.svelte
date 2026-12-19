<script lang="ts">
  import { startResize, type ResizeDirection } from './window-size';

  /** Zonas invisibles sobre los bordes y esquinas de la tarjeta: arrastrarlas agranda o achica el panel. */
  const grips: { direction: ResizeDirection; name: string }[] = [
    { direction: 'North', name: 'n' }, { direction: 'South', name: 's' },
    { direction: 'West', name: 'w' }, { direction: 'East', name: 'e' },
    { direction: 'NorthWest', name: 'nw' }, { direction: 'NorthEast', name: 'ne' },
    { direction: 'SouthWest', name: 'sw' }, { direction: 'SouthEast', name: 'se' },
  ];
</script>

{#each grips as grip (grip.direction)}
  <div class="grip {grip.name}" data-testid={`resize-${grip.name}`} aria-hidden="true"
    onpointerdown={(event) => { if (event.button === 0) { event.preventDefault(); startResize(grip.direction); } }}></div>
{/each}

<style>
  /* La ventana tiene 14 px transparentes por lado: las zonas cubren de 6 px afuera a 6 px adentro del borde de la tarjeta. */
  .grip { position: fixed; z-index: 50; }
  .n, .s { left: 20px; right: 20px; height: 12px; cursor: ns-resize; }
  .w, .e { top: 20px; bottom: 20px; width: 12px; cursor: ew-resize; }
  .n { top: 8px; } .s { bottom: 8px; } .w { left: 8px; } .e { right: 8px; }
  .nw, .ne, .sw, .se { width: 20px; height: 20px; }
  .nw { top: 8px; left: 8px; cursor: nwse-resize; } .se { bottom: 8px; right: 8px; cursor: nwse-resize; }
  .ne { top: 8px; right: 8px; cursor: nesw-resize; } .sw { bottom: 8px; left: 8px; cursor: nesw-resize; }
</style>

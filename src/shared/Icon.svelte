<script lang="ts" module>
  /** Trazos de 24×24 (estilo línea). `fill` pinta la figura en vez de trazarla. */
  const icons = {
    plus: { d: ['M5 12h14', 'M12 5v14'] },
    close: { d: ['M18 6 6 18', 'M6 6l12 12'] },
    screen: { d: ['M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z', 'M8 21h8', 'M12 17v4'] },
    camera: { d: ['M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z', 'M15 13a3 3 0 1 1-6 0a3 3 0 0 1 6 0z'] },
    image: { d: ['M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z', 'M11 9a2 2 0 1 1-4 0 2 2 0 0 1 4 0z', 'm21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21'] },
    minus: { d: ['M5 12h14'] },
    maximize: { d: ['M7 7h10v10H7z'] },
    restore: { d: ['M10 10h10v10H10z', 'M4 14V4h10v6'] },
    history: { d: ['M3 12a9 9 0 1 0 3-6.7L3 8', 'M3 3v5h5', 'M12 7v5l4 2'] },
    mic: { d: ['M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z', 'M19 10v2a7 7 0 0 1-14 0v-2', 'M12 19v3'] },
    volume: { d: ['M11 5 6 9H2v6h4l5 4z', 'M15.5 8.5a5 5 0 0 1 0 7', 'M19 5a10 10 0 0 1 0 14'] },
    share: { d: ['M4 12v7a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-7', 'M16 6l-4-4-4 4', 'M12 2v13'] },
    memory: { d: ['M12 3a4 4 0 0 0-4 4v1a3 3 0 0 0-2 5 3 3 0 0 0 2 4 4 4 0 0 0 8 0 3 3 0 0 0 2-4 3 3 0 0 0-2-5V7a4 4 0 0 0-4-4z', 'M12 3v18'] },
    settings: { d: ['M21 4h-7', 'M10 4H3', 'M21 12h-9', 'M8 12H3', 'M21 20h-5', 'M12 20H3', 'M14 2v4', 'M8 10v4', 'M16 18v4'] },
    send: { d: ['M3.7 3a.5.5 0 0 0-.7.6l2.9 7.7a2 2 0 0 1 0 1.4L3 20.4a.5.5 0 0 0 .7.6l18-8.5a.5.5 0 0 0 0-.9z', 'M6 12h16'] },
    stop: { d: ['M7 6h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1z'], fill: true },
    trash: { d: ['M3 6h18', 'M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6', 'M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2'] },
    down: { d: ['M12 5v14', 'm19 12-7 7-7-7'] },
    shield: { d: ['M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z'] },
    check: { d: ['M20 6 9 17l-5-5'] },
    copy: { d: ['M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2z', 'M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2'] },
    back: { d: ['m15 18-6-6 6-6'] },
    forward: { d: ['m9 18 6-6-6-6'] },
    question: { d: ['M7.9 20A9 9 0 1 0 4 16.1L2 22z', 'M9.1 9a3 3 0 0 1 5.8 1c0 2-3 3-3 3', 'M12 17h.01'] },
    listChecks: { d: ['m3 17 2 2 4-4', 'm3 7 2 2 4-4', 'M13 6h8', 'M13 12h8', 'M13 18h8'] },
    brand: { d: ['M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2z'], fill: true },
    cloud: { d: ['M17.5 19H9a7 7 0 1 1 6.7-9h1.8a4.5 4.5 0 1 1 0 9z'] },
    review: { d: ['M6 9v12', 'M18 15V8a2 2 0 0 0-2-2h-5', 'm13 3-3 3 3 3'], circles: [[6, 6, 3], [18, 18, 3]] },
    target: { d: [], circles: [[12, 12, 10], [12, 12, 6], [12, 12, 2]] },
    smile: { d: ['M8 14s1.5 2 4 2 4-2 4-2', 'M9 9h.01', 'M15 9h.01'], circles: [[12, 12, 10]] },
    users: { d: ['M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2', 'M22 21v-2a4 4 0 0 0-3-3.9', 'M16 3.1a4 4 0 0 1 0 7.8'], circles: [[9, 7, 4]] },
    qr: { d: ['M4 4h6v6H4z', 'M14 4h6v6h-6z', 'M4 14h6v6H4z', 'M14 14h2v2h-2z', 'M18 18h2v2h-2z', 'M20 14v.01', 'M14 20v.01'] },
    phone: { d: ['M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z', 'M12 18h.01'] },
    plug: { d: ['M12 22v-5', 'M9 8V2', 'M15 8V2', 'M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8z'] },
    save: { d: ['M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z', 'M17 21v-8H7v8', 'M7 3v5h8'] },
    edit: { d: ['M12 20h9', 'M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z'] },
    ban: { d: ['m4.9 4.9 14.2 14.2'], circles: [[12, 12, 10]] },
    link: { d: ['M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7', 'M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7'] },
    refresh: { d: ['M3 12a9 9 0 0 1 15-6.7L21 8', 'M21 3v5h-5', 'M21 12a9 9 0 0 1-15 6.7L3 16', 'M3 21v-5h5'] },
    search: { d: ['m21 21-4.3-4.3'], circles: [[11, 11, 8]] },
    listen: { d: ['M4 15v-3a8 8 0 0 1 16 0v3', 'M4 14h3v6H4z', 'M17 14h3v6h-3z'] },
  pin: { d: ['M12 17v5', 'M9 3h6l-1 6 3 3v2H7v-2l3-3z'] },
  play: { d: ['M6 4l14 8-14 8z'], fill: true },
    pause: { d: ['M8 5v14', 'M16 5v14'] },
    power: { d: ['M12 2v10', 'M18.4 6.6a9 9 0 1 1-12.8 0'] },
    file: { d: ['M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z', 'M14 2v6h6'] },
    eye: { d: ['M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7z'], circles: [[12, 12, 3]] },
    upload: { d: ['M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4', 'M17 8l-5-5-5 5', 'M12 3v12'] },    folder: { d: ['M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z'] },
    terminal: { d: ['M4 17l6-6-6-6', 'M12 19h8'] },
    code: { d: ['m16 18 6-6-6-6','m8 6-6 6 6 6'] },
    workflow: { d: ['M8.4 6 15.2 8.2', 'M15.8 10.6 8.2 17.2'], circles: [[6, 5, 3], [18, 9, 3], [6, 19, 3]] },
    clock: { d: ['M12 6v6l4 2'], circles: [[12, 12, 10]] },
    bolt: { d: ['M13 2 3 14h9l-1 8 10-12h-9z'] },
    activity: { d: ['M22 12h-4l-3 9L9 3l-3 9H2'] },
    bot: { d: ['M12 8V4H8', 'M7 8h10a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3v-6a3 3 0 0 1 3-3z', 'M2 14h2', 'M20 14h2', 'M9 13v2', 'M15 13v2'] },    book: { d: ['M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z', 'M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z'] },
  } as const;

  export type IconName = keyof typeof icons;
</script>

<script lang="ts">
  let { name, size = 18 }: { name: IconName; size?: number } = $props();
  const shape = $derived(icons[name]);
</script>

<svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false"
  fill={'fill' in shape && shape.fill ? 'currentColor' : 'none'} stroke="currentColor"
  stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
  {#each shape.d as path (path)}<path d={path} />{/each}
  {#if 'circles' in shape}{#each shape.circles as [cx, cy, r] (`${cx},${cy},${r}`)}<circle {cx} {cy} {r} />{/each}{/if}
</svg>

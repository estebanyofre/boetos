<script lang="ts">
  import { untrack } from 'svelte';
  import { formMessage, widgetText, type Widget } from './widgets';

  /** Dibuja un componente ya validado. Los textos llegan traducidos: cada app tiene los suyos. */
  let { widget, labels, onpropose }: {
    widget: Widget;
    labels: { agent: string; use: string };
    /** Deja un mensaje escrito para que la persona lo mire y lo envíe. Nunca envía solo. */
    onpropose?: (message: string) => void;
  } = $props();

  const colors = ['var(--aqua)', 'var(--coral, #e8795a)', 'var(--amber, #d9a441)', 'var(--violet, #8f7ad6)'];
  let order = $state<{ column: number; down: boolean } | null>(null);
  let values = $state(untrack(() => (widget.type === 'form' ? widget.fields.map((field) => field.value) : [])));

  const rows = $derived.by(() => {
    if (widget.type !== 'table') return [];
    if (!order) return widget.rows;
    const { column, down } = order;
    return [...widget.rows].sort((a, b) => {
      const [x, y] = [a[column], b[column]];
      const result = typeof x === 'number' && typeof y === 'number' ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true });
      return down ? -result : result;
    });
  });

  const chart = $derived.by(() => {
    if (widget.type !== 'bar' && widget.type !== 'line') return null;
    const all = widget.series.flatMap((serie) => serie.values);
    const top = Math.max(0, ...all);
    const bottom = Math.min(0, ...all);
    const span = top - bottom || 1;
    const y = (value: number) => 5 + (90 * (top - value)) / span;
    return { y, zero: y(0), step: 300 / widget.labels.length };
  });

  const slices = $derived.by(() => {
    if (widget.type !== 'pie') return [];
    const data = widget.series[0].values;
    const total = data.reduce((sum, value) => sum + value, 0) || 1;
    let from = 0;
    return data.map((value, index) => {
      const share = value / total;
      const slice = { share, offset: from, label: widget.labels[index], color: colors[index % colors.length], opacity: 1 - Math.floor(index / colors.length) * 0.2 };
      from += share;
      return slice;
    });
  });
</script>

<!-- El marco dice siempre que es contenido del agente: no puede pasar por una tarjeta de aprobación. -->
<figure class="widget" data-testid="widget">
  <figcaption><small>{labels.agent}</small>{#if widget.title}<strong>{widget.title}</strong>{/if}</figcaption>
  {#if widget.type === 'table'}
    <div class="scroll">
      <table>
        <thead>
          <tr>
            {#each widget.columns as column, index (index)}
              <th aria-sort={order?.column === index ? (order.down ? 'descending' : 'ascending') : 'none'}>
                <button type="button" onclick={() => (order = { column: index, down: order?.column === index && !order.down })}>{column}</button>
              </th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each rows as row, r (r)}
            <tr>{#each row as cell, c (c)}<td>{cell}</td>{/each}</tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if widget.type === 'compare'}
    <div class="items">
      {#each widget.items as item, index (index)}
        <section>
          <strong>{item.name}</strong>
          <ul>{#each item.points as point, p (p)}<li>{point}</li>{/each}</ul>
          {#if item.message && onpropose}<button type="button" class="act" onclick={() => onpropose(item.message)}>{labels.use}: {item.name}</button>{/if}
        </section>
      {/each}
    </div>
  {:else if widget.type === 'form'}
    <form onsubmit={(event) => { event.preventDefault(); if (widget.type === 'form') onpropose?.(formMessage(widget.message, values)); }}>
      {#each widget.fields as field, index (index)}
        <label>{field.label}
          {#if field.kind === 'choice'}
            <select bind:value={values[index]}>{#each field.options as option (option)}<option value={option}>{option}</option>{/each}</select>
          {:else if field.kind === 'range'}
            <input type="range" min={field.min} max={field.max} value={values[index]} oninput={(event) => (values[index] = event.currentTarget.value)} />
            <output>{values[index]}</output>
          {:else}
            <input type={field.kind} value={values[index]} oninput={(event) => (values[index] = event.currentTarget.value)} />
          {/if}
        </label>
      {/each}
      {#if onpropose}<button type="submit" class="act">{labels.use}</button>{/if}
    </form>
  {:else}
    {#if widget.type === 'pie'}
      <svg viewBox="0 0 100 100" class="pie" aria-hidden="true">
        {#each slices as slice, index (index)}
          <circle cx="50" cy="50" r="25" pathLength="1" fill="none" stroke={slice.color} stroke-width="50" opacity={slice.opacity}
            stroke-dasharray="{slice.share} 1" stroke-dashoffset={-slice.offset} transform="rotate(-90 50 50)" />
        {/each}
      </svg>
      <ul class="legend">
        {#each slices as slice, index (index)}<li><span style:background={slice.color} style:opacity={slice.opacity}></span>{slice.label} ({Math.round(slice.share * 100)} %)</li>{/each}
      </ul>
    {:else if chart}
      <svg viewBox="0 0 300 100" preserveAspectRatio="none" aria-hidden="true">
        <line x1="0" x2="300" y1={chart.zero} y2={chart.zero} stroke="currentColor" opacity=".4" vector-effect="non-scaling-stroke" />
        {#each widget.series as serie, s (s)}
          {#if widget.type === 'bar'}
            {#each serie.values as value, i (i)}
              <rect x={i * chart.step + chart.step * 0.1 + (s * chart.step * 0.8) / widget.series.length}
                width={(chart.step * 0.8) / widget.series.length} y={Math.min(chart.y(value), chart.zero)}
                height={Math.abs(chart.y(value) - chart.zero)} fill={colors[s]} />
            {/each}
          {:else}
            <polyline fill="none" stroke={colors[s]} stroke-width="2" vector-effect="non-scaling-stroke"
              points={serie.values.map((value, i) => `${i * chart.step + chart.step / 2},${chart.y(value)}`).join(' ')} />
          {/if}
        {/each}
      </svg>
      <div class="axis" aria-hidden="true">{#each widget.labels as label, i (i)}<span>{label}</span>{/each}</div>
      {#if widget.series.some((serie) => serie.name)}
        <ul class="legend">{#each widget.series as serie, s (s)}<li><span style:background={colors[s]}></span>{serie.name}</li>{/each}</ul>
      {/if}
    {/if}
    <pre class="sr-only">{widgetText(widget)}</pre>
  {/if}
</figure>

<style>
  .widget { margin: .5rem 0; padding: .6rem; border: 1px dashed var(--line, currentColor); border-radius: .6rem; min-width: 0; }
  figcaption { display: flex; flex-direction: column; margin-bottom: .4rem; }
  small { opacity: .7; }
  .scroll { overflow: auto; max-height: 20rem; }
  table { border-collapse: collapse; width: 100%; }
  th, td { border-bottom: 1px solid var(--line, currentColor); padding: .2rem .4rem; text-align: left; }
  th button { background: none; border: 0; color: inherit; font: inherit; font-weight: 700; cursor: pointer; padding: 0; }
  svg { width: 100%; height: 9rem; display: block; }
  .pie { width: 9rem; margin-inline: auto; }
  .axis { display: flex; font-size: .72rem; }
  .axis span { flex: 1; text-align: center; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .legend { list-style: none; padding: 0; margin: .3rem 0 0; display: flex; flex-wrap: wrap; gap: .6rem; font-size: .8rem; }
  .legend span { display: inline-block; width: .7em; height: .7em; margin-right: .3em; }
  .items { display: flex; flex-wrap: wrap; gap: .5rem; }
  .items section { flex: 1 1 9rem; min-width: 0; border: 1px solid var(--line, currentColor); border-radius: .4rem; padding: .4rem; }
  .items ul { padding-left: 1.1rem; margin: .3rem 0; }
  form { display: grid; gap: .4rem; }
  label { display: grid; gap: .2rem; }
  .act { justify-self: start; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: pre; }
  .widget { position: relative; overflow-wrap: anywhere; }
</style>

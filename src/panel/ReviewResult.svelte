<script lang="ts">
  import Markdown from '../shared/Markdown.svelte';
  import type { TaskResult } from '../shared/ipc.generated';
  import { lookup, t } from '../shared/i18n.svelte';
  import { describeLines, parseReview, type Reference } from './review-result';

  let { result }: { result: TaskResult } = $props();

  let parsed = $derived(parseReview(result));
  let selected = $state<string>();
  let detail = $derived(selected ? parsed.references[selected] : undefined);

  function where(reference: Reference) {
    const lines = describeLines(reference.newLines ?? reference.oldLines);
    return lines ? t('out.refLocation', { path: reference.path, lines }) : reference.path;
  }
</script>

{#snippet refs(ids: string[])}
  {#if ids.length}
    <span class="refs">
      {#each ids as id (id)}
        {@const known = parsed.references[id]}
        {#if known}
          <!-- Enlace interno: sólo muestra la ubicación; nunca navega. -->
          <a class="ref" href={`#ref-${id}`} title={where(known)} aria-label={t('out.refShow', { id })}
            aria-expanded={selected === id} onclick={(event) => { event.preventDefault(); selected = selected === id ? undefined : id; }}>{id}</a>
        {:else}
          <code class="ref unknown">{id}</code>
        {/if}
      {/each}
    </span>
  {/if}
{/snippet}

<div class="review-result">
  {#if parsed.sections.length}
    {#each parsed.sections as section, index (index)}
      <section class="part">
        {#if section.summary}<p class="summary">{section.summary}</p>{/if}
        {#if section.changes.length}
          <h4>{t('out.changes')}</h4>
          <ul>
            {#each section.changes as change, i (i)}
              <li><strong>{change.title}</strong> {@render refs(change.refs)}<p>{change.detail}</p></li>
            {/each}
          </ul>
        {/if}
        {#if section.risks.length}
          <h4>{t('out.risks')}</h4>
          <ul>
            {#each section.risks as risk, i (i)}
              <li>{risk.detail} {@render refs(risk.refs)}</li>
            {/each}
          </ul>
        {/if}
      </section>
    {/each}
  {:else}
    <Markdown source={parsed.summary}/>
  {/if}

  {#if parsed.subtasks.length && !parsed.overBudget}
    <details class="quiet" data-testid="review-subtasks">
      <summary>{t('out.subtasks', { n: parsed.subtasks.length })}</summary>
      <ol>
        {#each parsed.subtasks as task, index (index)}
          <li>{task.summary} {@render refs(task.refs)}</li>
        {/each}
      </ol>
    </details>
  {/if}
  {#if detail}
    <p class="ref-detail" role="status"><code>{detail.id}</code> {where(detail)}{detail.truncated ? ` · ${t('out.refTruncated')}` : ''}</p>
  {/if}

  {#if parsed.omissions.length}
    <details class="quiet">
      <summary>{t('out.omitted', { n: parsed.omissions.length })}</summary>
      <ul>
        {#each parsed.omissions as omission, i (i)}
          <li>{omission.path} · {lookup(`omission.${omission.reason}`, undefined, omission.reason)}</li>
        {/each}
      </ul>
    </details>
  {/if}

  <details class="quiet">
    <summary>{t('out.validation')}</summary>
    {#if !parsed.warnings.length && !parsed.repairUsed && !parsed.overBudget}
      <p>{t('out.validationOk')}</p>
    {/if}
    <ul>
      {#if parsed.repairUsed}<li>{t('out.repair')}</li>{/if}
      {#if parsed.overBudget}<li>{t('out.overBudget')}</li>{/if}
      {#each parsed.warnings as warning, i (i)}
        <li>{lookup(`out.warn.${warning.kind}`, { text: warning.text }, t('out.warn.other'))}</li>
      {/each}
    </ul>
  </details>
</div>

<style>
  .review-result { display: grid; gap: 6px; font-size: .9rem; }
  .part { display: grid; gap: 4px; }
  .summary { margin: 4px 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  h4 { margin: 8px 0 2px; font-size: .84rem; color: var(--aqua); }
  ul { margin: 0; padding-left: 18px; display: grid; gap: 4px; }
  li p { margin: 2px 0 0; color: var(--muted); font-size: .84rem; white-space: pre-wrap; overflow-wrap: anywhere; }
  li { overflow-wrap: anywhere; }
  .refs { display: inline-flex; flex-wrap: wrap; gap: 4px; margin-left: 4px; }
  .ref { font-family: ui-monospace, Consolas, monospace; font-size: .74rem; padding: 0 6px; border: 1px solid var(--outline); border-radius: 9px; }
  .ref[aria-expanded='true'] { background: var(--raised); }
  .ref-detail { margin: 4px 0 0; font-size: .82rem; border-left: 2px solid var(--aqua); padding-left: 8px; overflow-wrap: anywhere; }
  .quiet { font-size: .8rem; color: var(--muted); }
  .quiet summary { cursor: pointer; }
  ol { margin: 6px 0; padding-left: 22px; display: grid; gap: 6px; }
  ol li::marker { color: var(--aqua); }
  code { font-family: ui-monospace, Consolas, monospace; }
</style>

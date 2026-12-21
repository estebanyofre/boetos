<script lang="ts">
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import type { Diff } from './edit';
  import { isEmptyDiff } from './edit';
  import { preview } from './format';

  /** Cambios entre dos versiones, en texto: cada línea lleva su signo (+, −, ~) además del color. */
  let { diff }: { diff: Diff } = $props();
</script>

<section class="wf-diff-view" aria-label={t('wf.diff.title')} data-testid="wf:diff">
  <h3>{t('wf.diff.title')}</h3>
  {#if isEmptyDiff(diff)}
    <p class="muted" data-testid="wf:diff-empty">{t('wf.diff.none')}</p>
  {/if}
  <ul>
    {#each diff.addedNodes as id (id)}<li class="added"><span aria-hidden="true">+</span> {t('wf.diff.added')}: <code>{id}</code></li>{/each}
    {#each diff.removedNodes as id (id)}<li class="removed"><span aria-hidden="true">−</span> {t('wf.diff.removed')}: <code>{id}</code></li>{/each}
    {#each diff.changedNodes as change (change.id)}
      <li class="changed"><span aria-hidden="true">~</span> {t('wf.diff.changed')}: <code>{change.id}</code>
        <ul>{#each change.fields as field (field.path)}<li><code>{field.path}</code>: {preview(field.before, 80) || '∅'} → {preview(field.after, 80) || '∅'}</li>{/each}</ul>
      </li>
    {/each}
    {#each diff.triggers.added as id (id)}<li class="added"><span aria-hidden="true">+</span> {t('wf.diff.trigger')}: <code>{id}</code></li>{/each}
    {#each diff.triggers.removed as id (id)}<li class="removed"><span aria-hidden="true">−</span> {t('wf.diff.trigger')}: <code>{id}</code></li>{/each}
    {#each diff.triggers.changed as id (id)}<li class="changed"><span aria-hidden="true">~</span> {t('wf.diff.trigger')}: <code>{id}</code></li>{/each}
    {#each diff.addedEdges as edge (edge)}<li class="added"><span aria-hidden="true">+</span> {t('wf.diff.edge')}: {edge}</li>{/each}
    {#each diff.removedEdges as edge (edge)}<li class="removed"><span aria-hidden="true">−</span> {t('wf.diff.edge')}: {edge}</li>{/each}
    {#each diff.meta as line (line)}<li class="changed"><span aria-hidden="true">~</span> {line}</li>{/each}
  </ul>
  {#if diff.permissions.length}
    <h4 data-testid="wf:diff-perms">{t('wf.diff.perms')}</h4>
    <ul>{#each diff.permissions as line (line)}<li class="changed"><span aria-hidden="true">~</span> <code>{line}</code></li>{/each}</ul>
  {/if}
</section>

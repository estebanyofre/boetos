<script lang="ts">
  /**
   * Selector de temas de personaje (Ajustes › Avatar): elegir el predeterminado, abrir la
   * carpeta de temas, recargarla tras editar a mano y borrar los temas de la persona. Los
   * integrados no se borran. El cambio se aplica en vivo (el host emite `theme_changed`).
   */
  import { onMount } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Robot from '../shared/avatar/Robot.svelte';
  import ThemeCharacter from '../shared/theme/ThemeCharacter.svelte';
  import { manageThemes, themeName } from '../shared/theme/theme.svelte';
  import { lookup, locale, t } from '../shared/i18n.svelte';
  import type { ThemeAction, ThemeListView } from '../shared/ipc.generated';
  import { confirmAction } from './confirm.svelte';

  let list = $state<ThemeListView>({ themes: [], default_id: '', warnings: [] });
  let busy = $state(false);
  let error = $state('');

  onMount(() => void run({ action: 'list' }));

  /** Una operación a la vez; un fallo muestra su mensaje y conserva la lista anterior. */
  async function run(request: ThemeAction) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      list = await manageThemes(request);
    } catch (failure) {
      error = lookup(`themes.${failure}`, {}, t('themes.error'));
    } finally {
      busy = false;
    }
  }
</script>

<section class="themes" aria-labelledby="themes-title" data-testid="themes">
  <div class="row">
    <h2 id="themes-title">{t('themes.title')}</h2>
    <span class="tools">
      <Btn icon="file" label={t('themes.openDir')} variant="outline" disabled={busy}
        data-testid="theme-open-dir" onclick={() => run({ action: 'open_dir' })} />
      <Btn icon="refresh" label={t('themes.reload')} variant="outline" disabled={busy}
        data-testid="theme-reload" onclick={() => run({ action: 'reload' })} />
    </span>
  </div>
  <p class="help">{t('themes.lead')}</p>
  {#if error}<p role="alert" data-testid="theme-error">{error}</p>{/if}

  <ul class="cards">
    {#each list.themes as theme (theme.id)}
      <li class="card" class:current={theme.id === list.default_id} data-testid="theme-card" data-theme-id={theme.id}
        style:--card-accent={theme.palette.accent} style:--card-base={theme.palette.base}>
        <div class="thumb" aria-hidden="true">
          {#if theme.svg}
            <ThemeCharacter svg={theme.svg} visible={false} reduced/>
          {:else}
            <Robot visible={false} reduced/>
          {/if}
        </div>
        <div class="meta">
          <strong>{themeName(theme, locale.lang)}</strong>
          <span class="swatches" aria-hidden="true">
            {#each [theme.palette.base, theme.palette.surface, theme.palette.accent, theme.appear.color] as color, i (i)}
              <i style:background={color}></i>
            {/each}
          </span>
          <span class="badges">
            {#if theme.id === list.default_id}<em data-testid="theme-default">{t('themes.default')}</em>{/if}
            {#if theme.builtin}<em>{t('themes.builtin')}</em>{/if}
          </span>
        </div>
        <div class="actions">
          <Btn icon="check" label={t('themes.use')} variant="solid" data-testid="theme-use"
            disabled={busy || theme.id === list.default_id}
            onclick={() => run({ action: 'set_default', id: theme.id })} />
          {#if !theme.builtin}
            <Btn icon="trash" label={t('themes.delete')} variant="danger" data-testid="theme-delete" disabled={busy}
              onclick={async () => {
                if (await confirmAction(t('themes.deleteAsk', { name: themeName(theme, locale.lang) }))) {
                  await run({ action: 'delete', id: theme.id });
                }
              }} />
          {/if}
        </div>
      </li>
    {/each}
  </ul>

  {#if list.warnings.length}
    <div class="warnings" data-testid="theme-warnings">
      <p>{t('themes.skipped')}</p>
      <ul>
        {#each list.warnings as warning (warning.id)}
          <li><code>{warning.id}</code>: {warning.reason}</li>
        {/each}
      </ul>
    </div>
  {/if}
</section>

<style>
  .themes { margin: 0 0 22px; }
  .row { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h2 { margin: 0; font-size: 1rem; }
  .tools { display: flex; gap: 4px; }
  .help { margin: 6px 0 12px; color: var(--muted); font-size: .85rem; }
  .cards { list-style: none; margin: 0; padding: 0; display: grid; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); }
  .card { display: grid; grid-template-columns: 64px 1fr; gap: 6px 10px; align-items: center; padding: 10px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  .card.current { border-color: var(--aqua); box-shadow: 0 0 0 1px var(--aqua); }
  .thumb { width: 64px; height: 64px; border-radius: 10px; background: var(--card-base); border: 1px solid var(--card-accent); padding: 2px; }
  .meta { display: grid; gap: 4px; min-width: 0; }
  .meta strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .swatches { display: flex; gap: 4px; }
  .swatches i { width: 14px; height: 14px; border-radius: 50%; border: 1px solid var(--line); }
  .badges { display: flex; gap: 6px; flex-wrap: wrap; }
  .badges em { font-style: normal; font-size: .7rem; padding: 1px 7px; border-radius: 99px; background: var(--active); color: var(--aqua); }
  .actions { grid-column: 1 / -1; display: flex; gap: 6px; justify-content: flex-end; }
  .warnings { margin-top: 12px; font-size: .82rem; color: var(--muted); }
  .warnings ul { margin: 4px 0 0; padding-left: 18px; }
</style>

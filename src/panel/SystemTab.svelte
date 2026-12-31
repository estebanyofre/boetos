<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { locale, lookup, setLanguage, t } from '../shared/i18n.svelte';
  import type { LanguageSetting } from '../shared/ipc.generated';
  import { loadSfx, playPoseSound, saveSfx } from '../shared/avatar/sfx';
  import LimitsSection from './LimitsSection.svelte';
  import ShortcutSettings from './ShortcutSettings.svelte';
  import { setPanelSize, sizePresets, type SizePreset } from './window-size';

  let enabled = $state(false);
  let ready = $state(false);
  let busy = $state(false);
  let error = $state<string>();

  onMount(() => {
    invoke<boolean>('get_autostart')
      .then((value) => { enabled = value; })
      .catch((code) => { error = String(code); })
      .finally(() => { ready = true; });
  });

  let languageError = $state(false);
  /** Cambia el idioma en el momento; si no se pudo guardar, vuelve al que estaba. */
  async function changeLanguage(want: LanguageSetting) {
    const before = locale.lang;
    languageError = false;
    setLanguage(want);
    if (!isTauri()) return;
    try {
      await invoke('set_language', { language: want });
    } catch {
      setLanguage(before);
      languageError = true;
    }
  }

  let sizeError = $state(false);
  let sfx = $state(loadSfx());
  /** Guarda el cambio de sonidos; al subir el volumen se oye una muestra. */
  function changeSfx(sample = false) {
    saveSfx({ on: sfx.on, volume: sfx.volume });
    if (sample && sfx.on) playPoseSound('success_soft');
  }

  /** Deja el panel en uno de los tamaños predefinidos. */
  async function resize(preset: SizePreset) {
    sizeError = false;
    try {
      await setPanelSize(sizePresets[preset].width, sizePresets[preset].height);
    } catch {
      sizeError = true;
    }
  }

  /** Aplica el cambio y muestra el estado real que informa el sistema, no el pedido. */
  async function toggle(want: boolean) {
    busy = true;
    error = undefined;
    try {
      enabled = await invoke<boolean>('set_autostart', { enabled: want });
    } catch (code) {
      error = String(code);
      enabled = await invoke<boolean>('get_autostart').catch(() => !want);
    }
    busy = false;
  }
</script>

<section class="system" aria-label={t('tab.system')}>
  <label class="language" for="language">{t('settings.language')}
    <select id="language" data-testid="language" bind:value={() => locale.lang, (want) => void changeLanguage(want)}>
      <option value="es" lang="es">Español</option>
      <option value="en" lang="en">English</option>
    </select>
  </label>
  {#if languageError}<p role="alert" data-testid="language-error">{t('system.languageError')}</p>{/if}
  <label class="check-label" for="autostart">
    <input id="autostart" type="checkbox" data-testid="autostart" checked={enabled}
      disabled={!ready || busy} onchange={(event) => toggle(event.currentTarget.checked)} />
    {t('system.autostart')}
  </label>
  <p class="help">{t('system.autostartHelp')}</p>
  <ShortcutSettings />
  <LimitsSection />
  <h3 class="size-title">{t('system.sounds')}</h3>
  <label class="check-label" for="sfx-on">
    <input id="sfx-on" type="checkbox" data-testid="sfx-on" bind:checked={sfx.on} onchange={() => changeSfx(true)} />
    {t('system.soundsOn')}
  </label>
  <label class="volume" for="sfx-volume">{t('system.soundsVolume')}
    <input id="sfx-volume" type="range" min="0" max="1" step="0.05" disabled={!sfx.on} data-testid="sfx-volume"
      bind:value={sfx.volume} onchange={() => changeSfx(true)} />
  </label>
  <p class="help">{t('system.soundsHelp')}</p>
  <h3 class="size-title">{t('system.size')}</h3>
  <p class="help">{t('system.sizeHelp')}</p>
  <div class="sizes">
    {#each ['compact', 'normal', 'large'] as const as preset (preset)}
      <button type="button" class="secondary" data-testid={`panel-size-${preset}`} onclick={() => resize(preset)}>{t(`system.size.${preset}`)}</button>
    {/each}
  </div>
  {#if sizeError}<p role="alert" data-testid="size-error">{t('system.sizeError')}</p>{/if}
  {#if error}<p role="alert" data-testid="autostart-error">{lookup(`system.${error}`, {}, t('profiles.error'))}</p>{/if}
</section>

<style>
  .system { display: grid; gap: 2px; max-width: 640px; }
  .size-title { margin: 18px 0 0; font-size: .95rem; }
  .language { display: grid; gap: 4px; max-width: 320px; margin-bottom: 12px; font-size: .86rem; }
  .volume { display: grid; gap: 4px; margin-top: 8px; max-width: 320px; font-size: .86rem; }
  .sizes { display: flex; gap: 8px; margin-top: 8px; }
  .help { margin: 4px 0 0; color: var(--muted); font-size: .8rem; }
</style>

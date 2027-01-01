<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { isPermissionGranted, requestPermission } from '@tauri-apps/plugin-notification';
  import { onMount } from 'svelte';
  import Btn from '../../src/shared/Btn.svelte';
  import { addPlaceReminder, MIN_RADIUS, noPlaces, removePlace, removePlaceReminder, savePlace, type Place, type Places } from './places.ts';
  import { t } from './texts.ts';

  let data = $state<Places>(noPlaces);
  let name = $state('');
  let text = $state<Record<number, string>>({});
  let problem = $state('');
  let busy = $state(false);

  async function reload() {
    data = await invoke<Places>('places_read').catch(() => data);
  }

  /** Guarda sobre lo último que dejó Android (pudo avisar mientras tanto). */
  async function change(update: (current: Places) => Places) {
    problem = '';
    await reload();
    const next = update(data);
    try {
      await invoke('places_sync', { state: $state.snapshot(next) });
      data = next;
    } catch (failure) {
      problem = message(failure);
    }
  }

  const message = (failure: unknown) =>
    failure === 'location' ? t('places.noLocation') : failure === 'background' ? t('places.noBackground')
      : failure === 'notifications' ? t('error.notifications') : t('places.failed');

  /** Guarda el lugar donde está el teléfono ahora. La ubicación se pide recién acá. */
  async function saveHere() {
    if (!name.trim() || busy) return;
    busy = true;
    problem = '';
    try {
      const at = await invoke<{ lat: number; lon: number }>('places_locate');
      await change((current) => savePlace(current, { name, radius: MIN_RADIUS, at }));
      name = '';
    } catch (failure) {
      problem = message(failure);
    }
    busy = false;
  }

  async function remind(place: Place, on: 'arrive' | 'leave') {
    const value = text[place.id]?.trim();
    if (!value) return;
    if (!(await isPermissionGranted()) && (await requestPermission()) !== 'granted') {
      problem = t('error.notifications');
      return;
    }
    await change((current) => addPlaceReminder(current, place.id, value, on));
    if (!problem) text[place.id] = '';
  }

  function rename(place: Place) {
    const value = window.prompt(t('places.name'), place.name);
    if (value === null) return;
    const meters = window.prompt(t('places.radius'), String(place.radius));
    if (meters !== null) void change((current) => savePlace(current, { id: place.id, name: value, radius: Number(meters) }));
  }

  onMount(() => {
    void reload();
    // Al volver a la app puede haber recordatorios ya avisados.
    const shown = () => { if (!document.hidden) void reload(); };
    document.addEventListener('visibilitychange', shown);
    return () => document.removeEventListener('visibilitychange', shown);
  });
</script>

<section class="group" aria-labelledby="places-title">
  <div class="group-head"><h2 id="places-title">{t('places')}</h2></div>
  <ul class="reminders">
    {#each data.places as place (place.id)}
      <li class="row place">
        <div class="head">
          <span><strong>{place.name}</strong><small>{place.radius} m</small></span>
          <Btn icon="edit" label={t('places.edit', place.name)} onclick={() => rename(place)} />
          <Btn icon="trash" variant="danger" label={t('places.remove', place.name)}
            onclick={() => { if (window.confirm(t('places.removeAsk', place.name))) void change((current) => removePlace(current, place.id)); }} />
        </div>
        {#each data.reminders.filter((item) => item.place === place.id) as item (item.id)}
          <div class="head">
            <span>{item.text}<small>{t(`places.${item.on}`)}{#if item.fired} · {t('places.fired')}{/if}</small></span>
            <Btn icon="close" label={t('reminder.cancel', item.text)} onclick={() => change((current) => removePlaceReminder(current, item.id))} />
          </div>
        {/each}
        <input bind:value={text[place.id]} maxlength="300" placeholder={t('places.what')} aria-label="{t('places.what')} {place.name}" />
        <div class="actions">
          <button type="button" onclick={() => remind(place, 'arrive')}>{t('places.arrive')}</button>
          <button type="button" onclick={() => remind(place, 'leave')}>{t('places.leave')}</button>
        </div>
      </li>
    {/each}
  </ul>
  <form class="head" onsubmit={(event) => { event.preventDefault(); void saveHere(); }}>
    <input bind:value={name} maxlength="60" placeholder={t('places.name')} aria-label={t('places.name')} />
    <button type="submit" disabled={busy || !name.trim()}>{t('places.here')}</button>
  </form>
  <p class="muted hint">{t('places.note')}</p>
  {#if problem}<p class="error" role="alert">{problem}</p>{/if}
</section>

<style>
  .place { display: grid; gap: .4rem; }
  .head { display: flex; align-items: center; gap: .4rem; }
  .head span { flex: 1; display: grid; min-width: 0; overflow-wrap: anywhere; }
  .actions { display: flex; gap: .4rem; flex-wrap: wrap; }
  input { flex: 1; min-width: 0; padding: .5rem; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: .5rem; }
  button { padding: .5rem .7rem; font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--outline); border-radius: .5rem; }
</style>

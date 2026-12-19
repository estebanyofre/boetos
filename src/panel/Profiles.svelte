<script lang="ts">
  import { onMount, tick } from 'svelte';
  import Mcp from './Mcp.svelte';
  import Skills from './Skills.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { t, locale } from '../shared/i18n.svelte';
  import type { CatalogItemView, ProfilesView, ProfileInput, ProfileView } from '../shared/ipc.generated';

  let { back }: { back: () => void } = $props();
  let data = $state<ProfilesView>({ profiles: [], options: [] });
  let tools = $state<CatalogItemView[]>([]);
  let assigned = $state<string[]>([]);
  let selected = $state('');
  let current = $derived(data.profiles.find(p => p.id === selected));
  let available = $derived(data.options.some(o => o.provider_id === current?.provider_id &&
    o.model === current.model && o.reasoning.includes(current.reasoning)));
  let draft = $state<ProfileInput>();
  let editing = $state(false);
  let managing = $state(false);
  let skilling = $state(false);
  let index = $state(0);
  let expiry = $state('');
  let busy = $state(false);
  let failed = $state(false);
  let invalid = $state(false);
  let saved = $state(false);
  let pending = $state<'delete' | CatalogItemView>();
  let heading = $state<HTMLHeadingElement>();
  let nameField = $state<HTMLInputElement>();

  onMount(() => {
    heading?.focus();
    void run(() => refresh(''));
  });

  /** Serializa las operaciones para que una respuesta tardía no cambie de titular. */
  async function run(action: () => Promise<void>, mutation = false) {
    if (busy) return;
    busy = true;
    failed = invalid = saved = false;
    try {
      await action();
      saved = mutation;
    } catch (error) {
      if (draft && error === 'invalid_input') invalid = true;
      else failed = true;
      await tick();
      heading?.scrollIntoView({ block: 'nearest' });
    } finally {
      busy = false;
    }
  }

  /** Recarga desde el host y conserva el id solicitado si sigue vigente. */
  async function refresh(id: string) {
    selected = id;
    assigned = [];
    const [next, catalog] = await Promise.all([
      invoke<ProfilesView>('list_profiles'), invoke<CatalogItemView[]>('list_catalog')
    ]);
    data = next;
    tools = catalog;
    selected = next.profiles.find(p => p.id === id)?.id ?? next.profiles[0]?.id ?? '';
    if (available) {
      const items = await invoke<CatalogItemView[]>('effective_catalog_items', { profileId: selected });
      assigned = items.map(item => item.id);
    }
  }

  /** Edita una copia aislada. Convierte segundos Unix a la hora local del formulario. */
  async function begin(profile?: ProfileView) {
    saved = failed = invalid = false;
    editing = !!profile;
    index = Math.max(0, data.options.findIndex(o => o.provider_id === profile?.provider_id && o.model === profile.model));
    const option = data.options[index];
    draft = profile ? { ...profile } : {
      id: crypto.randomUUID(), name: '', kind: 'permanent', provider_id: option.provider_id,
      model: option.model, reasoning: option.reasoning[0]
    };
    if (!option.reasoning.includes(draft.reasoning)) draft.reasoning = option.reasoning[0];
    const date = new Date(profile?.expires_at ? profile.expires_at * 1000 : Date.now() + 3600000);
    expiry = new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 19);
    await tick();
    nameField?.focus();
  }

  /** Envía solo campos de la clase elegida. El host valida vigencia y compatibilidad. */
  function save(event: SubmitEvent) {
    event.preventDefault();
    if (!draft) return;
    const { id, name, kind, reasoning, prompt } = draft;
    const { provider_id, model } = data.options[index];
    const profile: ProfileInput = { id, name, kind, reasoning, provider_id, model };
    if (kind === 'temporary') {
      profile.prompt = prompt;
      profile.expires_at = Math.floor(new Date(expiry).getTime() / 1000);
    }
    void run(async () => {
      if (editing) await invoke('update_profile', { id, profile });
      else await invoke('create_profile', { profile });
      draft = undefined;
      await refresh(id);
    }, true);
  }

  /** Aplica la operación destructiva que el usuario acaba de confirmar. */
  function confirmChange() {
    const target = pending;
    if (!target) return;
    pending = undefined;
    void run(async () => {
      if (target === 'delete') await invoke('delete_profile', { id: selected });
      else await invoke('revoke_catalog_item_everywhere', { itemId: target.id });
      await refresh(selected);
    }, true);
  }

  /** Actualiza una asignación individual y vuelve a consultar los permisos efectivos. */
  function toggle(itemId: string) {
    void run(async () => {
      await invoke(!available || assigned.includes(itemId) ? 'revoke_catalog_item' : 'assign_catalog_item',
        { profileId: selected, itemId });
      await refresh(selected);
    }, true);
  }
</script>

{#if skilling}
  <Skills back={() => {
    skilling = false;
    void run(() => refresh(selected));
    void tick().then(() => heading?.focus());
  }} />
{:else if managing}
  <Mcp profiles={data.profiles} initial={selected} back={(id) => {
    managing = false;
    void run(() => refresh(id));
    void tick().then(() => heading?.focus());
  }} />
{:else}
<section class="settings profiles" aria-labelledby="profiles-title">
  <button class="link" disabled={busy} onclick={back}>‹ {t('settings.title')}</button>
  <div class="row">
    <h1 id="profiles-title" tabindex="-1" bind:this={heading}>{t('profiles.title')}</h1>
    {#if !draft && !pending}
      <button class="primary" disabled={busy || !data.options.length} data-testid="profile-new" onclick={() => begin()}>+ {t('profiles.new')}</button>
    {/if}
  </div>
  {#if failed || invalid}
    <p role="alert">{t(invalid ? 'profiles.invalid' : 'profiles.error')}</p>
  {:else if saved}
    <p role="status">{t('profiles.done')}</p>
  {/if}
  {#if draft}
    <form onsubmit={save}>
      <fieldset disabled={busy}>
        <div class="pair">
          <div>
            <label for="profile-name">{t('profiles.name')}</label>
            <input id="profile-name" data-testid="profile-name" bind:this={nameField} bind:value={draft.name} required maxlength="200" pattern=".*\S.*" />
          </div>
          <div>
            <label for="profile-kind">{t('profiles.kind')}</label>
            <select id="profile-kind" data-testid="profile-kind" disabled={editing} bind:value={draft.kind}>
              <option value="permanent">{t('profiles.permanent')}</option>
              <option value="temporary">{t('profiles.temporary')}</option>
            </select>
          </div>
        </div>
        <div class="pair">
          <div>
            <label for="profile-model">{t('profiles.model')}</label>
            <select id="profile-model" value={index} onchange={e => {
              index = e.currentTarget.selectedIndex;
              if (draft) draft.reasoning = data.options[index].reasoning[0];
            }}>
              {#each data.options as option, i (option)}
                <option value={i}>{option.provider_id} · {option.model}</option>
              {/each}
            </select>
          </div>
          <div>
            <label for="profile-reason">{t('profiles.reason')}</label>
            <select id="profile-reason" bind:value={draft.reasoning}>
              {#each data.options[index].reasoning as level (level)}
                <option value={level}>{t(`profiles.${level}`)}</option>
              {/each}
            </select>
          </div>
        </div>
        {#if draft.kind === 'temporary'}
          <div>
            <label for="profile-prompt">{t('profiles.prompt')}</label>
            <textarea id="profile-prompt" data-testid="profile-prompt" rows="3" required bind:value={draft.prompt}></textarea>
          </div>
          <div>
            <label for="profile-expiry">{t('profiles.expiry')}</label>
            <input id="profile-expiry" data-testid="profile-expiry" type="datetime-local" step="1" bind:value={expiry} required />
          </div>
        {/if}
        <div class="row">
          <button class="primary" data-testid="profile-save" type="submit">{t('profiles.save')}</button>
          <button class="secondary" type="button" onclick={() => { draft = undefined; invalid = failed = false; }}>{t('profiles.cancel')}</button>
        </div>
      </fieldset>
    </form>
  {:else if pending}
    <p>{pending === 'delete' ? t('profiles.remove', { name: current?.name ?? '' }) : t('profiles.clear', { name: pending.name })}</p>
    <div class="row">
      <button class="secondary" onclick={() => pending = undefined}>{t('profiles.cancel')}</button>
      <button class="secondary danger" data-testid="profile-confirm" onclick={confirmChange}>{t('profiles.confirm')}</button>
    </div>
  {:else}
    {#if !data.options.length && !busy && !failed}<p>{t('profiles.none')}</p>{/if}
    {#if current}
      <div>
        <label for="profile-select">{t('profiles.select')}</label>
        <select id="profile-select" data-testid="profile-select" disabled={busy} value={selected}
          onchange={e => { const id = e.currentTarget.value; void run(() => refresh(id)); }}>
          {#each data.profiles as p (p.id)}<option value={p.id}>{p.name} · {t(`profiles.${p.kind}`)}</option>{/each}
        </select>
      </div>
      <div class="row">
        <div class="info">
          <strong>{current.provider_id} · {current.model}</strong>
          <small>{t('profiles.reason')}: {t(`profiles.${current.reasoning}`)}</small>
          {#if current.expires_at}<small>{t('profiles.expiry')}: {new Date(current.expires_at * 1000).toLocaleString(locale.lang)}</small>{/if}
        </div>
        {#if current.kind !== 'predefined'}
          <button class="secondary" disabled={busy || failed || !data.options.length} data-testid="profile-edit" onclick={() => begin(current)}>{t('profiles.edit')}</button>
          <button class="link danger" disabled={busy} data-testid="profile-delete" onclick={() => pending = 'delete'}>{t('profiles.delete')}</button>
        {/if}
      </div>
      {#if !available && data.options.length}<p>{t('profiles.missing')}</p>{/if}
      <h2>{t('profiles.tools')}</h2>
      {#if !tools.length}<p>{t('profiles.empty')}</p>{/if}
      {#each tools as tool (tool.id)}
        {@const active = assigned.includes(tool.id)}
        <div class="row tool">
          <div class="info">
            <strong>{tool.name}</strong>
            <small>{#if active}<span>✓ {t('profiles.assigned')}</span>{/if}{tool.kind === 'skill' ? 'Skill' : 'MCP'} · {tool.version}{tool.read_only ? ` · ${t('profiles.read')}` : ''}</small>
          </div>
          <button class="secondary" data-testid="profile-toggle" disabled={busy || failed}
            aria-pressed={available ? active : undefined} onclick={() => toggle(tool.id)}>{t(active || !available ? 'profiles.revoke' : 'profiles.assign')}</button>
          <button class="link danger" disabled={busy} data-testid="profile-global" onclick={() => pending = tool}>{t('profiles.global')}</button>
        </div>
      {/each}
    {/if}
    <div class="row">
      <button class="secondary" data-testid="skills-open" disabled={busy} onclick={() => skilling = true}>{t('skills.title')}</button>
      <button class="secondary" data-testid="mcp-open" disabled={busy} onclick={() => managing = true}>{t('mcp.title')}</button>
      <button class="link" disabled={busy} onclick={() => run(() => refresh(selected))}>{t('profiles.refresh')}</button>
    </div>
  {/if}
</section>
{/if}

<style>
  .profiles { padding: 20px 24px; width: 100%; max-width: 640px; display: grid; align-content: start; grid-template-columns: minmax(0,1fr); gap: 14px; overflow-wrap: anywhere; }
  h1, h2, p { margin: 0; }
  h1 { font-size: 1.4rem; letter-spacing: -.02em; flex: 1 auto; }
  h1:focus { outline: none; }
  h2 { font-size: 1rem; border-top: 1px solid var(--line); padding-top: 16px; }
  .row, .pair { display: flex; gap: 12px; align-items: center; flex-wrap: wrap; }
  .pair > div, .info { flex: 1 1 180px; min-width: 0; }
  .pair > div:first-child { flex-grow: 2; }
  .link { color: var(--aqua); background: none; border: 0; padding: 4px 0; justify-self: start; text-decoration: none; }
  .link:hover { text-decoration: underline; }
  .danger, [role=alert] { color: #ffbbaa; }
  [role=status], small span { color: var(--aqua); }
  small span { margin-inline-end: .65em; }
  small, label, p { display: block; color: var(--muted); font-size: .88rem; }
  label { margin-bottom: 4px; }
  fieldset { min-width: 0; border: 0; padding: 0; margin: 0; display: grid; grid-template-columns: minmax(0,1fr); gap: 12px; }
  input, select, textarea { display: block; width: 100%; padding: 8px; font: inherit; background: var(--surface); color: var(--ink); border: 1px solid #3a5c66; border-radius: 8px; }
  textarea { resize: vertical; }
  :user-invalid { border-color: #ffbbaa; }
  .tool { padding-bottom: 12px; border-bottom: 1px solid var(--line); }
</style>

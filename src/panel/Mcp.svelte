<script lang="ts">
  import McpIsolation from './McpIsolation.svelte';
  import PathInput from './PathInput.svelte';
  import Btn from '../shared/Btn.svelte';
  import { onMount, tick } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { locale, lookup, t } from '../shared/i18n.svelte';
  import type { CatalogItemView, McpAction, McpApproval, McpGrantView, McpResult, McpSandboxView, McpView, ProfileView } from '../shared/ipc.generated';

  let { profiles, initial, back }: {profiles: ProfileView[]; initial: string; back?: (id: string) => void} = $props();
  let profile = $state('');
  let view = $state<McpView>({isolation: false, servers: [], audit: []});
  let id = $state('');
  let server = $derived(view.servers.find(s => s.id === id));
  let selected = $state('');
  let tool = $derived(server?.tools.find(d => d.name === selected));
  let assigned = $state(false);
  let adding = $state(false);
  let name = $state(''), version = $state(''), command = $state(''), args = $state('');
  /** Alta de un servidor remoto: dirección https y token opcional (el token solo viaja al host). */
  let remote = $state(false), url = $state(''), token = $state('');
  /** Aislamiento del servidor que se está agregando y copia editable del que se está viendo. */
  let sandbox = $state<McpSandboxView | null>(null), draft = $state<McpSandboxView | null>(null);
  /** Permisos «siempre» que la persona le dio al agente. */
  let grants = $state<McpGrantView[]>([]);
  let input = $state('{}');
  let busy = $state(false);
  let revoking = $state(false);
  let error = $state('');
  let output = $state<McpResult>();
  let dialog: HTMLDialogElement;
  let heading: HTMLHeadingElement;
  let prompt = $state<'discover'|'remove'|'run'>('discover');
  let approval = $state<McpApproval>();
  let disposed = false;

  onMount(() => {
    profile = initial;
    heading.focus();
    void manage();
    void loadGrants();
    return () => {
      disposed = true;
      if (approval) void answer(approval.token, false);
    };
  });

  /** Lista los permisos «siempre» del agente y las skills aprobadas; `revoke` quita uno y devuelve la lista nueva. */
  async function loadGrants(revoke?: McpGrantView) {
    try {
      grants = (await invoke<McpGrantView[]>('mcp_grants', {request: revoke ? {action: 'revoke', item_id: revoke.item_id, tool: revoke.tool, skill: revoke.skill} : {action: 'list'}})) ?? [];
    } catch { error ||= t('profiles.error'); }
  }

  /** Recarga las asignaciones efectivas del perfil actual. Ante un error, bloquea la llamada. */
  async function permissions() {
    assigned = false;
    if (!profile || !id) return;
    const items = await invoke<CatalogItemView[]>('effective_catalog_items', {profileId: profile});
    assigned = items.some(i => i.id === id);
  }

  /** Serializa cambios de selección y de catálogo. Se conservan los campos si el alta falla. */
  async function manage(request: McpAction = {action:'list'}) {
    if (busy) return;
    busy = true;
    error = '';
    output = undefined;
    try {
      const previous = view.servers;
      view = await invoke<McpView>('mcp_manage', {request});
      if (request.action === 'register') {
        id = view.servers.find(s => !previous.some(old => old.id === s.id))?.id ?? '';
        adding = false;
        name = version = command = args = url = token = '';
        remote = false;
      }
      if (request.action === 'register' || request.action === 'remove' || request.action === 'discover') {
        input = '{}';
        selected = '';
      }
      if (!server) id = view.servers[0]?.id ?? '';
      if (!tool) selected = server?.tools[0]?.name ?? '';
      draft = $state.snapshot(server?.sandbox ?? null);
      await permissions();
    } catch (e) {
      error = explain(e);
    } finally { busy = false; }
  }

  /** Un servidor aislado puede fallar por lo que no se le permitió: el mensaje lo dice. */
  function explain(e: unknown) {
    return e === 'transport' && server?.sandbox ? t('mcp.transportIsolated') : lookup(`mcp.${e}`, {}, t('profiles.error'));
  }

  /** Cambia el permiso de este perfil; el host lo comprueba de nuevo al ejecutar. */
  async function assign() {
    busy = true;
    output = undefined;
    error = '';
    try {
      await invoke(assigned ? 'revoke_catalog_item' : 'assign_catalog_item', {profileId: profile, itemId: id});
      await permissions();
    } catch { error = t('profiles.error'); }
    finally { busy = false; }
  }

  /** Revoca durante la ejecución sin liberar la selección hasta recibir el resultado del host. */
  async function revokeActive() {
    revoking = true;
    try {
      await invoke('revoke_catalog_item', {profileId: profile, itemId: id});
      assigned = false;
      input = '{}';
    } catch { error = t('profiles.error'); }
    finally { revoking = false; }
  }

  /** Abre la confirmación con los datos recibidos y sin reutilizar la decisión anterior. */
  async function ask(kind: typeof prompt) {
    prompt = kind;
    await tick();
    if (disposed || (kind === 'run' && !approval)) return;
    dialog.returnValue = '';
    dialog.showModal();
  }

  /** Envía únicamente la decisión y el identificador efímero emitido por el host. */
  async function answer(token: string, approve: boolean) {
    try { await invoke('mcp_respond', {token, approve}); }
    catch { if (!disposed) error = t('profiles.error'); }
  }

  /** Escape y los cierres sin valor rechazan la acción. */
  function closed() {
    const ok = dialog.returnValue === 'yes';
    dialog.returnValue = '';
    if (prompt === 'run') {
      if (approval) void answer(approval.token, ok);
    } else if (ok) void manage({action: prompt, id});
  }

  /** El host prepara la vista, espera la decisión por otro comando y devuelve solo texto. */
  async function run() {
    if (busy || !assigned || !tool?.enabled) return;
    busy = true;
    output = undefined;
    error = '';
    const preview = new Channel<McpApproval>();
    preview.onmessage = message => {
      if (disposed) { void answer(message.token, false); return; }
      approval = message;
      void ask('run');
    };
    try {
      output = await invoke<McpResult>('mcp_run', {profileId:profile, itemId:id, tool:selected, arguments:input, preview});
    } catch (e) {
      error = explain(e);
    } finally {
      approval = undefined;
      if (dialog?.open) dialog.close();
      try {
        view = await invoke<McpView>('mcp_manage', {request:{action:'list'}});
        await permissions();
      } catch { error ||= t('profiles.error'); }
      busy = false;
    }
  }
</script>

<section class="settings mcp" aria-labelledby="mcp-title">
  {#if back}<button class="link" disabled={busy} onclick={() => back(profile)}>‹ {t('profiles.title')}</button>{/if}
  <div class="row">
    <h1 tabindex="-1" id="mcp-title" bind:this={heading}>{t('mcp.title')}</h1>
    {#if !adding}
      <Btn icon="plus" label={t('mcp.add')} variant="solid" disabled={busy} data-testid="mcp-add" onclick={() => { adding = true; sandbox = view.isolation ? {network: true, folders: []} : null; error = ''; output = undefined; }} />
    {/if}
  </div>
  {#if adding}
    <form onsubmit={e => {
      e.preventDefault();
      void manage(remote
        ? {action:'register',name,version,command:'',args:[],url,token:token || null,sandbox:null}
        : {action:'register',name,version,command,args:args ? args.split('\n') : [],url:null,token:null,sandbox:$state.snapshot(sandbox)});
    }}>
      <fieldset disabled={busy}>
        <div class="row">
          <label>{t('profiles.name')}<input data-testid="mcp-name" required maxlength="100" bind:value={name} /></label>
          <label>{t('mcp.version')}<input data-testid="mcp-version" required maxlength="50" bind:value={version} /></label>
        </div>
        <label class="check"><input type="checkbox" data-testid="mcp-remote" bind:checked={remote} /> {t('mcp.remote')}</label>
        {#if remote}
          <label>{t('mcp.remoteUrl')}<input data-testid="mcp-url" required type="url" maxlength="2048" placeholder="https://" bind:value={url} /></label>
          <label>{t('mcp.remoteToken')}<input data-testid="mcp-token" type="password" autocomplete="off" maxlength="4096" bind:value={token} /></label>
        {:else}
          <label>{t('mcp.path')}<PathInput mode="file" required title={t('mcp.path')} maxlength={500} bind:value={command} testid="mcp-path" /></label>
          <label>{t('mcp.args')}<textarea data-testid="mcp-args" spellcheck="false" rows="3" bind:value={args}></textarea></label>
          {#if view.isolation}<McpIsolation bind:value={sandbox} />{:else}<p class="danger">{t('mcp.noIsolation')}</p>{/if}
        {/if}
        <p>{t('mcp.notice')}</p>
        <div class="row">
          <Btn icon="save" label={t('mcp.save')} variant="solid" data-testid="mcp-save" />
          <Btn icon="close" label={t('profiles.cancel')} variant="outline" type="button" onclick={() => { adding = false; error = ''; }} />
        </div>
      </fieldset>
    </form>
  {:else if server}
    <fieldset disabled={busy}>
      <div class="row">
        <label>{t('mcp.server')}
          <select value={id} onchange={e => { id = e.currentTarget.value; selected = ''; input = '{}'; void manage(); }}>
            {#each view.servers as s (s.id)}<option value={s.id}>{s.name} · {s.version}</option>{/each}
          </select>
        </label>
        <Btn icon="trash" label={t('profiles.delete')} variant="danger" data-testid="mcp-remove" onclick={() => ask('remove')} />
      </div>
      <code>{server.url ?? server.command}</code>
      {#if !server.url}
        {#if view.isolation}
          <details class="audit" data-testid="mcp-isolation">
            <summary>{t(server.sandbox ? 'mcp.isIsolated' : 'mcp.isTrusted')}</summary>
            <form class="isolation" onsubmit={e => { e.preventDefault(); void manage({action:'isolate',id,sandbox:$state.snapshot(draft)}); }}>
              {#key id}<McpIsolation bind:value={draft} />{/key}
              <Btn icon="save" label={t('mcp.isolationSave')} variant="outline" data-testid="mcp-isolation-save" />
            </form>
          </details>
        {:else}<p class="danger">{t('mcp.noIsolation')}</p>{/if}
      {/if}
      <div class="row">
        <Btn icon="search" label={t('mcp.discover')} variant="outline" data-testid="mcp-discover" onclick={() => ask('discover')} />
      </div>
      {#if profiles.length}
        <div class="row">
          <label>{t('profiles.select')}
            <select value={profile} onchange={e => { profile = e.currentTarget.value; input = '{}'; void manage(); }}>
              {#each profiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </select>
          </label>
          <Btn icon={assigned ? 'ban' : 'link'} variant="outline" data-testid="mcp-assign" onclick={assign} label={t(assigned ? 'profiles.revoke' : 'profiles.assign')} />
        </div>
      {:else}<p>{t('profiles.none')}</p>{/if}
      {#if !tool}<p>{t('mcp.none')}</p>
      {:else}
        <div class="row">
          <label>{t('mcp.tool')} ({server.tools.length})
            <select value={selected} onchange={e => { selected = e.currentTarget.value; input = '{}'; output = undefined; error = ''; }}>
              {#each server.tools as d (d.name)}<option value={d.name}>{d.enabled ? '✓ ' : ''}{d.name}</option>{/each}
            </select>
          </label>
          <Btn icon="power" variant={tool.enabled ? 'outline' : 'solid'} data-testid="mcp-enable" onclick={() => tool && manage({action:'enable',id,descriptor:tool.descriptor,enabled:!tool.enabled})} label={t(tool.enabled ? 'mcp.disable' : 'mcp.enable')} />
        </div>
        {#if tool.description}<p>{tool.description}</p>{/if}
        <details><summary>{t('mcp.schema')}</summary><pre>{tool.schema}</pre></details>
        {#if assigned && tool.enabled}
          <label>{t('mcp.input')}<textarea rows="3" data-testid="mcp-input" spellcheck="false" bind:value={input}></textarea></label>
          <Btn icon="play" label={t('mcp.review')} variant="solid" data-testid="mcp-run" onclick={run} />
        {:else if !assigned}<p>{t('mcp.assign')}</p>{/if}
      {/if}
    </fieldset>
  {:else if !busy}<p>{t('mcp.empty')}</p>{/if}
  {#if busy}
    <div class="row"><p role="status">{t('mcp.wait')}</p>
      {#if approval}
        <Btn icon="close" label={t('profiles.cancel')} variant="outline" onclick={() => approval && answer(approval.token,false)} />
        <Btn icon="ban" label={t('profiles.revoke')} variant="danger" data-testid="mcp-revoke-active" disabled={revoking || !assigned} onclick={revokeActive} />
      {/if}
    </div>
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  {#if output}
    <div role="status" data-testid="mcp-result"><strong class:danger={output.is_error}>{t(output.is_error ? 'mcp.tool_error' : 'mcp.succeeded')}</strong>
      <pre>{output.text || t('mcp.noText')}</pre>
    </div>
  {/if}
  {#if !adding}
    <details class="audit" data-testid="mcp-grants" open={grants.length > 0}>
      <summary>{t('mcp.grantsTitle')} ({grants.length})</summary>
      {#each grants as grant (`${grant.skill} ${grant.item_id} ${grant.tool}`)}
        <div class="entry">
          <strong>{grant.server} / {grant.tool}</strong>
          {#if grant.skill}<span>{t('mcp.grantSkill')}</span>{/if}
          {#if !grant.valid}<span>{t('mcp.grantStale')}</span>{/if}
          <Btn icon="ban" label={t('mcp.grantRevoke')} variant="outline" data-testid="mcp-grant-revoke" onclick={() => loadGrants(grant)} />
        </div>
      {:else}<p>{t('mcp.grantsEmpty')}</p>{/each}
    </details>
    <details class="audit" data-testid="mcp-audit">
      <summary>{t('mcp.audit')} ({view.audit.length})</summary>
      {#each view.audit as entry (entry.id)}
        <div class="entry">
          <strong>{view.servers.find(s => s.id === entry.item_id)?.name ?? entry.item_id} · {entry.version} / {entry.tool}</strong>
          <span class:success={entry.state === 'succeeded'}>{lookup(`mcp.${entry.state}`)}{entry.approved ? ` · ${t('mcp.approved')}` : ''}</span>
          <small>{profiles.find(p => p.id === entry.profile_id)?.name ?? entry.profile_id} · {new Date(entry.started_at * 1000).toLocaleString(locale.lang)}</small>
        </div>
      {:else}<p>{t('mcp.blank')}</p>{/each}
    </details>
    <Btn icon="refresh" label={t('profiles.refresh')} variant="plain" disabled={busy} onclick={() => manage()} />
  {/if}
</section>

<dialog bind:this={dialog} aria-labelledby="mcp-question" onclose={closed}>
  <h1 id="mcp-question">{t(prompt === 'run' ? 'mcp.review' : prompt === 'remove' ? 'mcp.remove' : 'mcp.start')}</h1>
  {#if server}
    <strong>{approval?.name ?? server.name} · {approval?.version ?? server.version}</strong>
    <pre>{JSON.stringify(server.url ? [server.url] : [approval?.command ?? server.command, ...(approval?.args ?? server.args)], null, 2)}</pre>
  {/if}
  {#if approval}
    <strong>{profiles.find(p => p.id === approval?.profile_id)?.name ?? approval.profile_id} / {approval.tool}</strong>
    <pre>{approval.arguments}</pre>
  {/if}
  {#if prompt !== 'remove'}<p class="danger">{t(server?.sandbox ? 'mcp.warningIsolated' : 'mcp.warning')}</p>{/if}
  <form method="dialog" class="row">
    <Btn icon="close" label={t('profiles.cancel')} variant="outline" value="no" />
    <Btn icon={prompt === 'remove' ? 'trash' : 'check'} variant={prompt === 'remove' ? 'danger' : 'solid'} data-testid="mcp-confirm" value="yes" label={t(prompt === 'run' ? 'mcp.approve' : prompt === 'remove' ? 'profiles.delete' : 'mcp.start')} />
  </form>
</dialog>

<style>
  .mcp, fieldset { display:grid; grid-template-columns:minmax(0,1fr); gap:14px; align-content:start; }
  .mcp { padding:20px 24px; width:100%; max-width:640px; overflow-wrap:anywhere; }
  h1 { font-size:1.4rem; letter-spacing:-.02em; }
  fieldset { min-width:0; margin:0; padding:0; border:0; }
  .row { display:flex; align-items:end; gap:10px; flex-wrap:wrap; }
  .row h1 { flex:1 1 210px; align-self:center; }
  label { flex:1 1 160px; min-width:0; }
  p, label, small, code { color:var(--muted); font-size:.88rem; margin:0; }
  input, select, textarea { display:block; width:100%; margin-top:4px; padding:8px; font:inherit; font-size:1rem; color:var(--ink); background:var(--surface); border:1px solid var(--outline); border-radius:8px; }
  textarea, pre, code { font: .86rem/1.5 Consolas, monospace; unicode-bidi:plaintext; }
  textarea { resize:vertical; }
  pre { white-space:pre-wrap; overflow-wrap:anywhere; background:var(--base); border-left:2px solid var(--line); padding:10px; max-height:28vh; overflow:auto; }
  .link, summary { color:var(--aqua); background:none; padding:6px 0; border:0; cursor:pointer; }
  .link:hover, summary:hover { text-decoration:underline; }
  button { justify-self:start; }
  .danger, [role=alert] { color:#ffbbaa; }
  .isolation { display:grid; gap:12px; padding:10px 0; }
  .audit, .entry { border-top:1px solid var(--line); padding-top:10px; }
  .entry { display:grid; gap:3px; padding-bottom:10px; }
  .entry span { color:var(--muted); font-size:.9rem; }
  .entry span.success { color:var(--aqua); }
  dialog { width:min(440px,92vw); padding:20px; max-height:90dvh; color:var(--ink); background:var(--surface); border:1px solid var(--outline); border-radius:12px; overflow-wrap:anywhere; }
  dialog:modal { overscroll-behavior:contain; }
  dialog::backdrop { background:#061017cf; overflow:hidden; overscroll-behavior:contain; }
  dialog h1 { margin-bottom:14px; }
  dialog form { justify-content:end; margin-top:18px; }
</style>

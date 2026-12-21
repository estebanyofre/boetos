<script lang="ts">
  import { onMount } from 'svelte';
  import { isTauri } from '@tauri-apps/api/core';
  import Icon from '../shared/Icon.svelte';
  import { setLanguage, t, type MessageKey } from '../shared/i18n.svelte';
  import { wf, init, back, enter, approve, activate, pause, remove, runNow, setAllPaused, type ViewMode } from './store.svelte';
  import WorkflowList from './WorkflowList.svelte';
  import WorkflowCanvas from './WorkflowCanvas.svelte';
  import StepList from './StepList.svelte';
  import RunTrace from './RunTrace.svelte';
  import PermissionsPanel from './PermissionsPanel.svelte';
  import RunDialog from './RunDialog.svelte';
  import ImportDialog from './ImportDialog.svelte';
  import { baseType } from './graph';

  let dialog = $state<'run' | 'import' | null>(null);
  let confirming = $state(false);
  const views: ViewMode[] = ['canvas', 'steps', 'json'];

  onMount(() => {
    setLanguage(navigator.language.toLowerCase().startsWith('en') ? 'en' : 'es');
    let stop = () => {};
    void init().then((off) => (stop = off));
    return () => stop();
  });

  const detail = $derived(wf.detail);
  const record = $derived(detail?.record ?? null);
  const steps = $derived(wf.runDetail?.steps ?? null);
  const subNodes = $derived(
    (record?.definition.nodes ?? []).filter((node) => baseType(node.type) === 'flow.sub_workflow'),
  );
  const subTarget = (params: unknown) => ((params as { workflow?: string } | null)?.workflow ?? '');

  function onViewKey(event: KeyboardEvent) {
    const at = views.indexOf(wf.view);
    if (event.key === 'ArrowRight') wf.view = views[(at + 1) % views.length];
    else if (event.key === 'ArrowLeft') wf.view = views[(at + views.length - 1) % views.length];
    else return;
    event.preventDefault();
  }
</script>

<div class="wf-app" data-native={isTauri()}>
  <header class="wf-top">
    <h1><Icon name="workflow" size={20} /> {t('wf.title')}</h1>
    <div class="wf-actions">
      {#if wf.config}
        <button class="wf-btn" aria-pressed={wf.config.paused} data-testid="wf:pause-all"
          onclick={() => void setAllPaused(!wf.config!.paused)}>
          <Icon name={wf.config.paused ? 'play' : 'pause'} size={14} />
          {wf.config.paused ? t('wf.resumeAll') : t('wf.pauseAll')}
        </button>
      {/if}
      <button class="wf-btn" onclick={() => (dialog = 'import')} data-testid="wf:import-open"><Icon name="plus" size={14} /> {t('wf.import')}</button>
    </div>
  </header>
  {#if wf.config?.paused}<p class="wf-banner" role="status">{t('wf.pausedAll')}</p>{/if}
  {#if wf.error}<p class="wf-banner err" role="alert" data-testid="wf:error">{wf.error}</p>{/if}

  <div class="wf-body">
    <aside><WorkflowList /></aside>

    <main>
      {#if record && detail}
        <header class="wf-head">
          <div class="crumbs">
            {#if wf.stack.length > 1}
              <button class="wf-btn" onclick={() => void back()} data-testid="wf:back"><Icon name="back" size={14} /> {t('wf.back')}</button>
            {/if}
            <h2>{record.name} <small>{record.id} · v{record.current_version}</small></h2>
            <span class="wf-chip" data-status={record.status}>{t(`wf.status.${record.status}` as MessageKey)}</span>
          </div>
          <div class="wf-actions">
            {#if record.status === 'draft'}
              <button class="wf-btn primary" disabled={wf.busy || detail.issues.length > 0} data-testid="wf:approve"
                onclick={() => void approve(record.id, record.current_version)}><Icon name="check" size={14} /> {t('wf.approve')}</button>
            {/if}
            {#if record.status === 'approved' || record.status === 'paused'}
              <button class="wf-btn primary" disabled={wf.busy} data-testid="wf:activate" onclick={() => void activate(record.id)}><Icon name="play" size={14} /> {t('wf.activate')}</button>
            {/if}
            {#if record.status === 'active'}
              <button class="wf-btn" disabled={wf.busy} data-testid="wf:pause" onclick={() => void pause(record.id)}><Icon name="pause" size={14} /> {t('wf.pause')}</button>
            {/if}
            <button class="wf-btn" disabled={wf.busy || (record.status !== 'active' && record.status !== 'paused' && record.status !== 'approved')}
              data-testid="wf:run" onclick={() => (dialog = 'run')}><Icon name="play" size={14} /> {t('wf.runNow')}</button>
            {#if confirming}
              <span class="wf-confirm" role="alertdialog" aria-label={t('wf.confirmDelete')}>
                {t('wf.confirmDelete')}
                <button class="wf-btn danger" data-testid="wf:delete-yes" onclick={() => { confirming = false; void remove(record.id); }}>{t('wf.yes')}</button>
                <button class="wf-btn" onclick={() => (confirming = false)}>{t('wf.no')}</button>
              </span>
            {:else}
              <button class="wf-btn danger" data-testid="wf:delete" onclick={() => (confirming = true)}><Icon name="trash" size={14} /> {t('wf.delete')}</button>
            {/if}
          </div>
        </header>

        {#if record.definition.description}<p class="muted wf-desc">{record.definition.description}</p>{/if}
        <ul class="wf-triggers" aria-label={t('wf.triggers')}>
          {#each detail.summary.triggers as sentence (sentence)}<li>{sentence}</li>{/each}
        </ul>
        {#if detail.issues.length}
          <ul class="wf-issues" role="alert" data-testid="wf:issues">
            {#each detail.issues as issue (issue.path + issue.code)}<li><code>{issue.path}</code> {issue.message}</li>{/each}
          </ul>
        {/if}

        <div class="wf-tabs" role="tablist" aria-label={t('wf.view.aria')}>
          {#each views as view (view)}
            <button role="tab" id="wf-tab-{view}" aria-selected={wf.view === view} aria-controls="wf-view" tabindex={wf.view === view ? 0 : -1}
              data-testid="wf:view:{view}" onclick={() => (wf.view = view)} onkeydown={onViewKey}>{t(`wf.view.${view}` as MessageKey)}</button>
          {/each}
        </div>
        <div id="wf-view" class="wf-view" role="tabpanel" aria-labelledby="wf-tab-{wf.view}">
          {#if wf.view === 'canvas'}
            <WorkflowCanvas definition={record.definition} catalog={wf.catalog} {steps} selected={wf.selectedNode} onselect={(id) => (wf.selectedNode = id)} />
          {:else if wf.view === 'steps'}
            <StepList definition={record.definition} catalog={wf.catalog} {steps} selected={wf.selectedNode} onselect={(id) => (wf.selectedNode = id)} />
          {:else}
            <pre class="wf-json" tabindex="0" aria-label={t('wf.view.json')} data-testid="wf:json">{JSON.stringify(record.definition, null, 2)}</pre>
          {/if}
        </div>
        {#if subNodes.length}
          <p class="wf-subs">
            {t('wf.subs')}:
            {#each subNodes as node (node.id)}
              {#if subTarget(node.params)}
                <button class="wf-btn" data-testid="wf:enter:{node.id}" onclick={() => void enter(subTarget(node.params))}>
                  <Icon name="forward" size={12} /> {subTarget(node.params)}
                </button>
              {/if}
            {/each}
          </p>
        {/if}
      {:else}
        <div class="wf-placeholder" data-testid="wf:placeholder"><p class="muted">{wf.ready ? t('wf.pick') : t('wf.loading')}</p></div>
      {/if}
    </main>

    {#if record && detail}
      <aside class="wf-side">
        <PermissionsPanel summary={detail.summary} definition={record.definition} />
        <RunTrace />
      </aside>
    {/if}
  </div>

  {#if dialog}
    <div class="wf-modal" role="presentation">
      {#if dialog === 'run' && record}
        <RunDialog definition={record.definition} oncancel={() => (dialog = null)}
          onrun={(inputs, dry) => { dialog = null; void runNow(record.id, inputs, dry); }} />
      {:else if dialog === 'import'}
        <ImportDialog onclose={() => (dialog = null)} />
      {/if}
    </div>
  {/if}
</div>

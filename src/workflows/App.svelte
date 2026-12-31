<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke, isTauri } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Icon from '../shared/Icon.svelte';
  import { lookup, setLanguage, t, type MessageKey } from '../shared/i18n.svelte';
  import { watchLanguage } from '../shared/language';
  import {
    wf, init, back, enter, approve, activate, pause, remove, runNow, setAllPaused, setLimit, compare, clearCompare, seeProposal, restore, refresh, open as openWorkflow,
    type ViewMode,
  } from './store.svelte';
  import {
    ed, blank, startEdit, stopEdit, undo, redo, insert, link, unlink, move, removeSelection, copySelection, pasteClipboard,
    addStickyNote, flushJson, pending, save, saveAll, saveAndClose, extractSelection, rehearse, validateNow,
  } from './editor.svelte';
  import WorkflowList from './WorkflowList.svelte';
  import WorkflowCanvas from './WorkflowCanvas.svelte';
  import StepList from './StepList.svelte';
  import RunTrace from './RunTrace.svelte';
  import PermissionsPanel from './PermissionsPanel.svelte';
  import RunDialog from './RunDialog.svelte';
  import ImportDialog from './ImportDialog.svelte';
  import Modal from './Modal.svelte';
  import Palette from './Palette.svelte';
  import Inspector from './Inspector.svelte';
  import MetaPanel from './MetaPanel.svelte';
  import DiffView from './DiffView.svelte';
  import { baseType } from './graph';
  import { diffDefinitions, issueTarget, mergeForDiff, notes as notesOf, positions } from './edit';
  import { dateTime } from './format';
  import * as api from './api';
  import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
  import type { Workflow } from '../shared/workflow-ipc/Workflow';
  import { locale } from '../shared/i18n.svelte';

  type Dialog = 'run' | 'import' | 'new' | 'rename' | 'shortcuts' | 'guard' | 'extract' | null;
  let dialog = $state<Dialog>(null);
  const dialogLabel = $derived(dialog === 'run' ? t('wf.inputsTitle') : dialog === 'import' ? t('wf.importTitle')
    : dialog === 'rename' ? t('wf.rename') : dialog === 'extract' ? t('wf.extract')
    : dialog === 'shortcuts' ? t('wf.shortcuts') : dialog === 'guard' ? t('wf.guard.title') : t('wf.new'));
  function closeDialog() {
    dialog = null;
    pendingGuard = null;
  }
  /** Workflow cuyo borrado espera confirmación. */
  let confirming = $state<string | null>(null);
  let sideTab = $state<'inspector' | 'meta' | 'problems' | 'runs'>('inspector');
  let pendingGuard = $state<(() => void) | null>(null);
  let newName = $state('');
  let newTemplate = $state('');
  let templates = $state<Workflow[]>([]);
  let groupName = $state('');
  const views: ViewMode[] = ['canvas', 'steps', 'json'];

  // Titlebar propia (TK #61): la ventana no tiene decoración nativa, así que
  // minimizar, maximizar/restaurar y cerrar son botones de esta página.
  let maximized = $state(false);
  const winMinimize = () => void getCurrentWindow().minimize().catch(() => {});
  const winToggleMax = () =>
    void getCurrentWindow()
      .toggleMaximize()
      .then(() => getCurrentWindow().isMaximized())
      .then((value) => (maximized = value))
      .catch(() => {});
  const winClose = () => void getCurrentWindow().close().catch(() => {});

  // Anchos de los paneles laterales, persistidos (TK #61).
  const clampW = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));
  function loadWidth(key: string, fallback: number, min: number, max: number): number {
    try {
      const value = Number(localStorage.getItem(key));
      return value >= min && value <= max ? value : fallback;
    } catch {
      return fallback;
    }
  }
  let leftW = $state(loadWidth('boetos.workflows.leftW', 280, 180, 480));
  let rightW = $state(loadWidth('boetos.workflows.rightW', 300, 220, 560));
  function savePanels() {
    try {
      localStorage.setItem('boetos.workflows.leftW', String(Math.round(leftW)));
      localStorage.setItem('boetos.workflows.rightW', String(Math.round(rightW)));
    } catch {
      /* sin persistencia: los anchos valen igual durante la sesión */
    }
  }

  /** Arrastra un divisor: el izquierdo mueve la lista; el derecho, el panel lateral. */
  function dragSplitter(which: 'left' | 'right', event: PointerEvent) {
    event.preventDefault();
    const startX = event.clientX;
    const startLeft = leftW;
    const startRight = rightW;
    const move = (pointer: PointerEvent) => {
      const delta = pointer.clientX - startX;
      if (which === 'left') leftW = clampW(startLeft + delta, 180, 480);
      else rightW = clampW(startRight - delta, 220, 560);
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      savePanels();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  }

  /** El mismo ajuste con el teclado, de a 16 px por flecha. */
  function splitKey(which: 'left' | 'right', event: KeyboardEvent) {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    const step = event.key === 'ArrowRight' ? 16 : -16;
    if (which === 'left') leftW = clampW(leftW + step, 180, 480);
    else rightW = clampW(rightW - step, 220, 560);
    savePanels();
  }

  onMount(() => {
    if (!isTauri()) setLanguage(navigator.language.toLowerCase().startsWith('en') ? 'en' : 'es');
    const stopLanguage = watchLanguage();
    let stop = () => {};
    // Abrir desde una tarjeta del chat pasa por el mismo aviso que abrir desde la lista.
    void init((id) => guard(() => void openWorkflow(id, true))).then((off) => (stop = off));
    let unlisten: (() => void) | undefined;
    if (isTauri()) {
      const win = getCurrentWindow();
      const update = () => void win.isMaximized().then((value) => (maximized = value)).catch(() => {});
      update();
      void win.onResized(update).then((off) => (unlisten = off)).catch(() => {});
    }
    return () => {
      stop();
      stopLanguage();
      unlisten?.();
    };
  });

  const detail = $derived(wf.detail);
  const record = $derived(detail?.record ?? null);

  /** Si el workflow abierto ya tiene token de webhook; `null` mientras no se sabe. */
  let webhookSaved = $state<boolean | null>(null);
  /** Token recién generado: se muestra una vez y se olvida al cambiar de workflow o cerrar. */
  let webhookToken = $state('');
  /** Reemplazar un token corta a quien lo usa: el botón pide un segundo clic. */
  let webhookAsking = $state(false);
  const webhookId = $derived(
    record?.definition.triggers.some((trigger) => baseType(trigger.type) === 'trigger.webhook') ? record.id : null,
  );

  $effect(() => {
    const id = webhookId;
    webhookToken = '';
    webhookSaved = null;
    webhookAsking = false;
    if (!isTauri() || !id) return;
    invoke<boolean>('workflow_webhook_status', { id })
      .then((saved) => { if (id === webhookId) webhookSaved = saved; })
      .catch((error) => { if (id === webhookId) wf.error = String(error); });
  });

  /** Genera un token nuevo; si había uno, deja de valer y por eso se confirma antes. */
  async function newToken() {
    const id = webhookId;
    if (!isTauri() || !id) return;
    if (webhookSaved && !webhookAsking) {
      webhookToken = '';
      webhookAsking = true;
      return;
    }
    webhookAsking = false;
    try {
      const token = await invoke<string>('workflow_webhook_token', { id });
      if (id !== webhookId) return;
      webhookToken = token;
      webhookSaved = true;
    } catch (error) {
      wf.error = String(error);
    }
  }

  const editing = $derived(ed.on && ed.def !== null);
  const proposed = $derived(wf.proposal ? detail?.proposed : undefined);
  /** La definición que se muestra: el borrador en edición, el cambio propuesto o la guardada. */
  const shown = $derived<Workflow | null>(editing ? ed.def : (proposed?.definition ?? record?.definition ?? null));
  /** Resumen y permisos de lo que se muestra: los de la propuesta, si es lo que se está mirando. */
  const summary = $derived(proposed?.summary ?? detail?.summary);
  const steps = $derived(wf.runDetail?.steps ?? null);
  const subNodes = $derived((shown?.nodes ?? []).filter((node) => baseType(node.type) === 'flow.sub_workflow'));
  const subTarget = (params: unknown) => ((params as { workflow?: string } | null)?.workflow ?? '');
  const issues = $derived(editing ? ed.issues : (detail?.issues ?? []));

  /** Diff visual: la versión elegida contra la actual (o el borrador en edición). */
  const diff = $derived(wf.cmp && shown ? diffDefinitions(wf.cmp.definition, shown) : null);
  const merged = $derived(wf.cmp && shown ? mergeForDiff(wf.cmp.definition, shown) : null);
  const canvasDefinition = $derived(merged?.merged ?? shown);
  const problems = $derived.by(() => {
    const map = new Map<string, string[]>();
    if (!shown) return map;
    for (const issue of issues) {
      const target = issueTarget(shown, issue.path);
      if (target) map.set(target, [...(map.get(target) ?? []), issue.message]);
    }
    return map;
  });
  const pinnedSet = $derived(new Set(Object.keys(ed.pins)));
  const lone = $derived(wf.selection.length === 1 ? wf.selection[0] : null);
  const isAgentDraft = $derived(!!record && record.status === 'draft' && record.origin === 'agent' && record.current_version > 1);
  const widest = $derived(detail?.versions.length ? detail.versions[0].version : 0);

  /** Pide confirmar si hay cambios sin guardar antes de hacer `action`. */
  function guard(action: () => void) {
    if (editing && pending()) {
      pendingGuard = action;
      dialog = 'guard';
    } else {
      if (editing) stopEdit();
      action();
    }
  }

  /** Cambia de vista; al salir del JSON se aplica lo escrito, y si no se puede leer no se sale. */
  function show(view: ViewMode) {
    if (editing && view !== 'json' && !flushJson()) return;
    wf.view = view;
  }

  function onViewKey(event: KeyboardEvent) {
    const at = views.indexOf(wf.view);
    if (event.key === 'ArrowRight') show(views[(at + 1) % views.length]);
    else if (event.key === 'ArrowLeft') show(views[(at + views.length - 1) % views.length]);
    else return;
    event.preventDefault();
  }

  async function beginEdit() {
    if (!record) return;
    clearCompare();
    await startEdit(record.definition, record.id);
    sideTab = 'inspector';
  }

  async function openNew() {
    templates = [];
    try {
      const view = await api.manage({ action: 'templates' });
      if (view.kind === 'templates') templates = view.templates;
    } catch {
      /* sin plantillas: queda el workflow vacío */
    }
    newName = '';
    newTemplate = '';
    dialog = 'new';
  }

  function freshId(wanted: string): string {
    const stem = wanted.toLowerCase().replace(/[^a-z0-9_]+/g, '_').replace(/^[^a-z_]+/, '').replace(/_+$/, '') || 'workflow';
    const taken = new Set(wf.list.map((item) => item.id));
    if (!taken.has(stem)) return stem;
    for (let i = 2; ; i++) if (!taken.has(`${stem}_${i}`)) return `${stem}_${i}`;
  }

  async function createNew() {
    const name = newName.trim() || t('wf.new.defaultName');
    const base = templates.find((item) => item.id === newTemplate);
    const id = freshId(name);
    const definition = base ? ({ ...JSON.parse(JSON.stringify(base)), id, name } as Workflow) : blank(id, name);
    dialog = null;
    wf.stack = [];
    await startEdit(definition, null);
  }

  async function duplicate() {
    if (!record) return;
    const name = `${record.name} ${t('wf.copySuffix')}`;
    const definition = { ...JSON.parse(JSON.stringify(record.definition)), id: freshId(`${record.id}_copia`), name } as Workflow;
    await startEdit(definition, null);
  }

  async function rename() {
    if (!record) return;
    const name = newName.trim();
    dialog = null;
    if (!name || name === record.name) return;
    await startEdit({ ...record.definition, name } as Workflow, record.id);
    if (await saveAll()) {
      stopEdit();
      await openWorkflow(record.id);
    }
  }

  function palette(at: { x: number; y: number }, from: string | null = null, port: string | null = null) {
    ed.palette = { x: at.x, y: at.y, from, port };
  }

  function insertSpec(spec: ComponentSpec) {
    const where = ed.palette ?? { x: 80 + (ed.def?.nodes.length ?? 0) * 30, y: 80 + (ed.def?.nodes.length ?? 0) * 30, from: null, port: null };
    insert(spec, { x: where.x, y: where.y }, where.from, where.port);
    ed.palette = null;
    sideTab = 'inspector';
  }

  function jumpTo(path: string) {
    if (!shown) return;
    const target = issueTarget(shown, path);
    if (target) {
      wf.selection = [target];
      sideTab = 'inspector';
    }
  }

  function selectIds(ids: string[]) {
    wf.selection = ids;
  }

  async function doExtract() {
    const name = groupName.trim() || t('wf.extract.defaultName');
    dialog = null;
    if (await extractSelection(name)) await validateNow();
  }

  /** Atajos del editor; no actúan mientras se escribe en un campo. */
  function keydown(event: KeyboardEvent) {
    // Detrás de un diálogo los atajos no actúan.
    if (!editing || document.querySelector('dialog:modal')) return;
    const target = event.target as HTMLElement;
    const typing = ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName);
    const mod = event.ctrlKey || event.metaKey;
    if (mod && event.key.toLowerCase() === 's') {
      event.preventDefault();
      void save();
    } else if (typing) {
      return;
    } else if (mod && event.key.toLowerCase() === 'z') {
      event.preventDefault();
      if (event.shiftKey) redo();
      else undo();
    } else if (mod && event.key.toLowerCase() === 'y') {
      event.preventDefault();
      redo();
    } else if (mod && event.key.toLowerCase() === 'c') {
      copySelection();
    } else if (mod && event.key.toLowerCase() === 'v') {
      event.preventDefault();
      pasteClipboard();
    } else if (mod && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      palette({ x: 80, y: 80 });
    } else if (event.key === 'Delete' || event.key === 'Backspace') {
      if (wf.selection.length) {
        event.preventDefault();
        removeSelection();
      }
    }
  }
</script>

<svelte:window onkeydown={keydown} />

<div class="wf-app" data-native={isTauri()} data-editing={editing}>
  <header class="wf-top">
    <h1 data-tauri-drag-region><Icon name="workflow" size={20} /> {t('wf.title')}</h1>
    <div class="wf-drag" data-tauri-drag-region></div>
    <div class="wf-actions">
      {#if wf.config}
        <button class="wf-btn" aria-pressed={wf.config.paused} data-testid="wf:pause-all"
          onclick={() => void setAllPaused(!wf.config!.paused)}>
          <Icon name={wf.config.paused ? 'play' : 'pause'} size={14} />
          {wf.config.paused ? t('wf.resumeAll') : t('wf.pauseAll')}
        </button>
      {/if}
      <button class="wf-btn" onclick={() => guard(() => (dialog = 'import'))} data-testid="wf:import-open"><Icon name="plus" size={14} /> {t('wf.import')}</button>
      <button class="wf-btn primary" onclick={() => guard(() => void openNew())} data-testid="wf:new"><Icon name="plus" size={14} /> {t('wf.new')}</button>
    </div>
    <div class="wf-winbtns">
      <button class="wf-winbtn" data-testid="wf:win-min" aria-label={t('wf.window.minimize')} onclick={winMinimize}><Icon name="minus" size={16} /></button>
      <button class="wf-winbtn" data-testid="wf:win-max" aria-label={t(maximized ? 'wf.window.restore' : 'wf.window.maximize')} onclick={winToggleMax}><Icon name={maximized ? 'restore' : 'maximize'} size={14} /></button>
      <button class="wf-winbtn close" data-testid="wf:win-close" aria-label={t('wf.close')} onclick={winClose}><Icon name="close" size={16} /></button>
    </div>
  </header>
  {#if wf.config?.paused}<p class="wf-banner" role="status">{t('wf.pausedAll')}</p>{/if}
  {#if wf.error}
    <p class="wf-banner err" role="alert" data-testid="wf:error">{lookup(`wf.err.${wf.error}`, {}, wf.error)}
      <button class="wf-btn" aria-label={t('wf.dismiss')} title={t('wf.dismiss')} data-testid="wf:error-close" onclick={() => (wf.error = null)}><Icon name="close" size={12} /></button></p>
  {/if}
  {#if wf.loadError}<p class="wf-banner err" role="alert" data-testid="wf:load-error">{lookup(`wf.err.${wf.loadError}`, {}, wf.loadError)}
    <button class="wf-btn" data-testid="wf:reload" onclick={() => void refresh()}>{t('conv.retry')}</button></p>{/if}
  {#if ed.message}<p class="wf-banner err" role="alert" data-testid="wf:edit-error">{ed.message.startsWith('wf.') ? t(ed.message as MessageKey) : ed.message}</p>{/if}

  <div class="wf-body" style="--wf-left:{leftW}px;--wf-right:{rightW}px">
    <aside id="wf-list-pane">
      <WorkflowList onpick={(id) => guard(() => void openWorkflow(id))} />
      {#if wf.config}
        <fieldset class="wf-limits" data-testid="wf:limits">
          <legend>{t('wf.limits')}</legend>
          <label>{t('wf.limits.perHour')}<input type="number" min="1" max="10000" value={wf.config.runs_per_hour} data-testid="wf:limit-hour"
            onchange={(event) => void setLimit('runs_per_hour', event.currentTarget.valueAsNumber)} /></label>
          <label>{t('wf.limits.atOnce')}<input type="number" min="1" max="32" value={wf.config.simultaneous} data-testid="wf:limit-once"
            onchange={(event) => void setLimit('simultaneous', event.currentTarget.valueAsNumber)} /></label>
        </fieldset>
      {/if}
    </aside>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (separador interactivo: arrastre y flechas ajustan el ancho) -->
    <div class="wf-splitter left" role="separator" aria-orientation="vertical" tabindex="0"
      aria-controls="wf-list-pane" aria-valuemin={180} aria-valuemax={480}
      aria-label={t('wf.split.left')} aria-valuenow={Math.round(leftW)} data-testid="wf:split-left"
      onpointerdown={(event) => dragSplitter('left', event)} onkeydown={(event) => splitKey('left', event)}></div>

    <main>
      {#if shown && (record || editing)}
        <header class="wf-head">
          <div class="crumbs">
            {#if wf.stack.length > 1 && !editing}
              <button class="wf-btn" onclick={() => void back()} data-testid="wf:back"><Icon name="back" size={14} /> {t('wf.back')}</button>
            {/if}
            <h2>{shown.name} <small>{shown.id}{record && !editing ? ` · v${record.current_version}` : ''}</small></h2>
            {#if editing}
              <span class="wf-chip" data-testid="wf:editing">{pending() ? t('wf.unsaved') : t('wf.saved')}</span>
            {:else if record}
              <span class="wf-chip" data-status={record.status}>{t(`wf.status.${record.status}` as MessageKey)}</span>
            {/if}
          </div>

          {#if editing}
            <div class="wf-actions" role="toolbar" aria-label={t('wf.toolbar')}>
              <button class="wf-btn" disabled={!ed.past.length} onclick={undo} data-testid="wf:undo" title="Ctrl+Z"><Icon name="back" size={14} /> {t('wf.undo')}</button>
              <button class="wf-btn" disabled={!ed.future.length} onclick={redo} data-testid="wf:redo" title="Ctrl+Y"><Icon name="forward" size={14} /> {t('wf.redo')}</button>
              <button class="wf-btn" onclick={() => palette({ x: 80, y: 80 })} data-testid="wf:add" title="Ctrl+K"><Icon name="plus" size={14} /> {t('wf.add')}</button>
              <button class="wf-btn" disabled={!wf.selection.length} onclick={copySelection} data-testid="wf:copy" title="Ctrl+C">{t('wf.copy')}</button>
              <button class="wf-btn" disabled={!ed.clip} onclick={pasteClipboard} data-testid="wf:paste" title="Ctrl+V">{t('wf.paste')}</button>
              <button class="wf-btn" onclick={() => addStickyNote(120, 120)} data-testid="wf:add-note">{t('wf.addNote')}</button>
              <button class="wf-btn" disabled={wf.selection.length < 2} onclick={() => { groupName = ''; dialog = 'extract'; }} data-testid="wf:extract">{t('wf.extract')}</button>
              <button class="wf-btn" disabled={ed.busy} onclick={() => void rehearse()} data-testid="wf:rehearse"><Icon name="play" size={14} /> {t('wf.rehearse')}</button>
              <button class="wf-btn" onclick={() => (dialog = 'shortcuts')} data-testid="wf:shortcuts">{t('wf.shortcuts')}</button>
              <button class="wf-btn primary" disabled={ed.busy || !pending()} onclick={() => void save()} data-testid="wf:save" title="Ctrl+S"><Icon name="save" size={14} /> {t('wf.save')}</button>
              <button class="wf-btn" disabled={ed.busy} onclick={() => void saveAndClose()} data-testid="wf:save-close">{t('wf.saveClose')}</button>
              <button class="wf-btn" onclick={() => guard(() => {})} data-testid="wf:discard">{t('wf.close')}</button>
            </div>
          {:else if record}
            <div class="wf-actions">
              {#if record.status === 'draft'}
                <button class="wf-btn primary" disabled={wf.busy || (detail?.issues.length ?? 0) > 0} data-testid="wf:approve"
                  onclick={() => void approve(record.id, record.current_version)}><Icon name="check" size={14} /> {t('wf.approve')}</button>
              {/if}
              {#if record.status === 'approved' || record.status === 'paused'}
                <button class="wf-btn primary" disabled={wf.busy || (detail?.issues.length ?? 0) > 0} data-testid="wf:activate" onclick={() => void activate(record.id)}><Icon name="play" size={14} /> {t('wf.activate')}</button>
              {/if}
              {#if record.status === 'active'}
                <button class="wf-btn" disabled={wf.busy} data-testid="wf:pause" onclick={() => void pause(record.id)}><Icon name="pause" size={14} /> {t('wf.pause')}</button>
              {/if}
              <button class="wf-btn" disabled={wf.busy || (record.status !== 'active' && record.status !== 'paused' && record.status !== 'approved')}
                data-testid="wf:run" onclick={() => (dialog = 'run')}><Icon name="play" size={14} /> {t('wf.runNow')}</button>
              <button class="wf-btn" data-testid="wf:edit" onclick={() => void beginEdit()}><Icon name="edit" size={14} /> {t('wf.edit')}</button>
              <button class="wf-btn" data-testid="wf:duplicate" onclick={() => void duplicate()}>{t('wf.duplicate')}</button>
              <button class="wf-btn" data-testid="wf:rename" onclick={() => { newName = record.name; dialog = 'rename'; }}>{t('wf.rename')}</button>
              <button class="wf-btn danger" data-testid="wf:delete" onclick={() => (confirming = record.id)}><Icon name="trash" size={14} /> {t('wf.delete')}</button>
            </div>
          {/if}
        </header>

        {#if isAgentDraft && !editing && !wf.cmp && record}
          <p class="wf-banner" role="status" data-testid="wf:agent-banner">
            {t('wf.agentProposed')}
            <button class="wf-btn" data-testid="wf:see-changes" onclick={() => void compare(record.current_version - 1)}>{t('wf.seeChanges')}</button>
          </p>
        {/if}
        {#if detail?.proposed && !wf.proposal && !editing}
          <p class="wf-banner" role="status" data-testid="wf:proposal-banner">
            {t('wf.proposal.pending')}
            <button class="wf-btn" data-testid="wf:see-proposal" onclick={seeProposal}>{t('wf.proposal.see')}</button>
          </p>
        {/if}
        {#if wf.cmp && !editing && record}
          <div class="wf-cmp" data-testid="wf:cmp">
            <p class="wf-banner" role="status">{wf.proposal ? t('wf.proposal.comparing', { current: record.current_version }) : t('wf.comparing', { version: wf.cmp.version, current: record.current_version })}
              {#if record.status === 'draft'}
                <button class="wf-btn primary" disabled={wf.busy || (detail?.issues.length ?? 0) > 0} data-testid="wf:cmp-approve"
                  onclick={() => void approve(record.id, record.current_version)}>{t('wf.approve')}</button>
                <button class="wf-btn danger" disabled={wf.busy} data-testid="wf:cmp-reject" onclick={() => void restore(wf.cmp!.version)}>{t('wf.reject')}</button>
              {/if}
              <button class="wf-btn" onclick={clearCompare}>{t('wf.close')}</button>
            </p>
            {#if diff}<DiffView {diff} />{/if}
          </div>
        {/if}

        {#if shown.description && !editing}<p class="muted wf-desc">{shown.description}</p>{/if}
        {#if !editing}
          <ul class="wf-triggers" aria-label={t('wf.triggers')}>
            {#each summary?.triggers ?? [] as sentence, index (index)}<li>{sentence}</li>{/each}
            {#each wf.triggers.filter((item) => item.workflow_id === record?.id) as item (item.trigger_id)}
              {#if item.measurements || item.last_error}
                <li class="muted" data-testid="wf:probe:{item.trigger_id}">
                  {t('wf.probe', { id: item.trigger_id, count: item.measurements })}
                  {#if item.last_measurement_at}· {t('wf.probe.last')}: {dateTime(item.last_measurement_at, locale.lang)}{/if}
                  {#if item.last_error}<span class="bad">· {t('wf.probe.error')}: {item.last_error}</span>{/if}
                </li>
              {/if}
            {/each}
          </ul>
          {#if record}
            {#each record.definition.triggers.filter((trigger) => baseType(trigger.type) === 'trigger.webhook') as trigger (trigger.id)}
              <div class="wf-webhook" data-testid="wf:webhook:{trigger.id}">
                <code>POST http://127.0.0.1:47821/w/{record.id}/{trigger.id}</code>
              </div>
            {/each}
            {#if webhookId && webhookSaved !== null}
              <div class="wf-webhook" data-testid="wf:webhook-token">
                {#if webhookToken}
                  <code data-testid="wf:token-value">{webhookToken}</code>
                  <span role="status">{t('wf.webhook.once')}</span>
                {:else}
                  <span role={webhookAsking ? 'alert' : undefined}>{t(webhookAsking ? 'wf.webhook.ask' : webhookSaved ? 'wf.webhook.saved' : 'wf.webhook.none')}</span>
                {/if}
                <span class="wf-actions">
                  <button class="wf-btn" data-testid="wf:token-new" onclick={() => void newToken()}>{t(webhookSaved ? 'wf.webhook.rotate' : 'wf.webhook.new')}</button>
                  {#if webhookAsking}<button class="wf-btn" data-testid="wf:token-keep" onclick={() => webhookAsking = false}>{t('wf.webhook.keep')}</button>{/if}
                </span>
              </div>
            {/if}
          {/if}
        {/if}
        {#if issues.length && !editing}
          <ul class="wf-issues" role="alert" data-testid="wf:issues">
            {#each issues as issue, index (index)}<li><code>{issue.path}</code> {issue.message}</li>{/each}
          </ul>
        {/if}

        <div class="wf-tabs" role="tablist" aria-label={t('wf.view.aria')}>
          {#each views as view (view)}
            <button role="tab" id="wf-tab-{view}" aria-selected={wf.view === view} aria-controls="wf-view" tabindex={wf.view === view ? 0 : -1}
              data-testid="wf:view:{view}" onclick={() => show(view)} onkeydown={onViewKey}>{t(`wf.view.${view}` as MessageKey)}</button>
          {/each}
        </div>
        <div id="wf-view" class="wf-view" role="tabpanel" aria-labelledby="wf-tab-{wf.view}">
          {#if wf.view === 'canvas' && canvasDefinition}
            <WorkflowCanvas definition={canvasDefinition} catalog={wf.catalog} {steps} selected={wf.selection} onselect={selectIds}
              editable={editing && !wf.cmp} marks={merged?.marks} {problems} pinned={pinnedSet}
              onconnect={(from, port, to) => link(from, port, to)} onmove={move}
              onpalette={(at, from, port) => palette(at, from, port)}
              ondeleteedge={(from, port, to) => unlink(from, port, to)} />
          {:else if wf.view === 'steps' && canvasDefinition}
            <StepList definition={canvasDefinition} catalog={wf.catalog} {steps} selected={wf.selection} onselect={selectIds}
              onadd={editing ? () => palette({ x: 80, y: 80 + (ed.def?.nodes.length ?? 0) * 100 }) : undefined} marks={merged?.marks} />
          {:else if editing}
            <textarea class="wf-json edit" spellcheck="false" value={ed.json ?? JSON.stringify(ed.def, null, 2)}
              oninput={(event) => { ed.json = event.currentTarget.value; ed.jsonError = null; }} aria-label={t('wf.view.json')} data-testid="wf:json-edit"></textarea>
            <div class="wf-actions">
              <button class="wf-btn primary" data-testid="wf:json-apply" disabled={ed.json === null} onclick={flushJson}>{t('wf.json.apply')}</button>
              {#if ed.json !== null}<button class="wf-btn" data-testid="wf:json-discard" onclick={() => (ed.json = ed.jsonError = null)}>{t('wf.guard.discard')}</button>{/if}
              {#if ed.jsonError}<span class="wf-error" role="alert" data-testid="wf:json-error">{ed.jsonError.startsWith('wf.') ? t(ed.jsonError as MessageKey) : ed.jsonError}</span>{/if}
            </div>
          {:else}
             <!-- svelte-ignore a11y_no_noninteractive_tabindex (el foco permite desplazar el JSON con el teclado) -->
             <pre class="wf-json" tabindex="0" aria-label={t('wf.view.json')} data-testid="wf:json">{JSON.stringify(shown, null, 2)}</pre>
          {/if}
        </div>
        {#if subNodes.length && !editing}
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
        <div class="wf-placeholder" data-testid="wf:placeholder"><p class="muted">{wf.ready && !wf.stack.length ? t('wf.pick') : t('wf.loading')}</p></div>
      {/if}
    </main>

    {#if shown && (record || editing)}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (separador interactivo: arrastre y flechas ajustan el ancho) -->
      <div class="wf-splitter right" role="separator" aria-orientation="vertical" tabindex="0"
        aria-controls="wf-side-pane" aria-valuemin={220} aria-valuemax={560}
        aria-label={t('wf.split.right')} aria-valuenow={Math.round(rightW)} data-testid="wf:split-right"
        onpointerdown={(event) => dragSplitter('right', event)} onkeydown={(event) => splitKey('right', event)}></div>
      <aside class="wf-side" id="wf-side-pane">
        {#if editing}
          <div class="wf-tabs" role="tablist" aria-label={t('wf.side')}>
            {#each ['inspector', 'meta', 'problems', 'runs'] as tab (tab)}
              <button role="tab" aria-selected={sideTab === tab} data-testid="wf:side:{tab}" onclick={() => (sideTab = tab as typeof sideTab)}>
                {t(`wf.side.${tab}` as MessageKey)}{tab === 'problems' && ed.issues.length ? ` (${ed.issues.length})` : ''}</button>
            {/each}
          </div>
          {#if sideTab === 'inspector'}
            {#if lone}<Inspector id={lone} />{:else if wf.selection.length > 1}<p class="muted">{t('wf.multi', { count: wf.selection.length })}</p>{:else}<p class="muted">{t('wf.pick')}</p>{/if}
          {:else if sideTab === 'meta'}
            <MetaPanel />
          {:else if sideTab === 'problems'}
            {#if ed.issues.length === 0}<p class="ok" role="status" data-testid="wf:valid">{t('wf.valid')}</p>{/if}
            <ul class="wf-issues plain" data-testid="wf:problems">
              {#each ed.issues as issue, index (index)}
                <li><button class="wf-link" data-testid="wf:jump" onclick={() => jumpTo(issue.path)}><code>{issue.path}</code> {issue.message}</button></li>
              {/each}
            </ul>
          {:else}
            <RunTrace />
          {/if}
        {:else if detail}
          <PermissionsPanel summary={summary!} definition={proposed?.definition ?? record!.definition} />
          <section class="wf-versions" aria-label={t('wf.versions')} data-testid="wf:versions">
            <h3>{t('wf.versions')}</h3>
            <ul>
              {#each detail.versions as version (version.version)}
                <li>
                  <span>v{version.version} · {t(`wf.origin.${version.author}` as MessageKey)} · {dateTime(version.created_at, locale.lang)}</span>
                  {#if version.version !== widest}
                    <button class="wf-btn" data-testid="wf:compare:{version.version}" onclick={() => void compare(version.version)}>{t('wf.compare')}</button>
                    <button class="wf-btn" data-testid="wf:restore:{version.version}" onclick={() => void restore(version.version)}>{t('wf.restore')}</button>
                  {:else}<small class="muted">{t('wf.current')}</small>{/if}
                </li>
              {/each}
            </ul>
          </section>
          <RunTrace />
        {/if}
      </aside>
    {/if}
  </div>

  {#if ed.palette}
    <Modal label={t('wf.palette')} onclose={() => (ed.palette = null)}><Palette from={ed.palette.from} oninsert={insertSpec} onclose={() => (ed.palette = null)} /></Modal>
  {/if}
  {#if wf.grants}
    <Modal alert label={t('wf.grants.title')} onclose={() => (wf.grants = null)}>
      <div class="wf-dialog" data-testid="wf:grants">
        <h3>{t('wf.grants.title')}</h3>
        <p>{t('wf.grants.body')}</p>
        <ul>{#each wf.grants.tools as tool (tool)}<li><code>{tool}</code></li>{/each}</ul>
        <div class="wf-actions">
          <button class="wf-btn" onclick={() => (wf.grants = null)}>{t('wf.no')}</button>
          <button class="wf-btn danger" data-testid="wf:grants-yes" onclick={() => void approve(wf.grants!.id, wf.grants!.version, true)}>{t('wf.grants.confirm')}</button>
        </div>
      </div>
    </Modal>
  {/if}
  {#if record && confirming === record.id}
    <Modal alert label={t('wf.confirmDelete')} onclose={() => (confirming = null)}>
      <div class="wf-dialog" data-testid="wf:delete-ask">
        <h3>{t('wf.confirmDelete')}</h3>
        <p>{record.name}</p>
        <div class="wf-actions">
          <button class="wf-btn" onclick={() => (confirming = null)}>{t('wf.no')}</button>
          <button class="wf-btn danger" data-testid="wf:delete-yes" onclick={() => { confirming = null; void remove(record.id); }}>{t('wf.delete')}</button>
        </div>
      </div>
    </Modal>
  {/if}
  {#if wf.widenRestore !== null}
    <Modal alert label={t('wf.widening.title')} onclose={() => (wf.widenRestore = null)}>
      <div class="wf-dialog" data-testid="wf:widening-restore">
        <h3>{t('wf.widening.title')}</h3>
        <p>{t('wf.widening.body')}</p>
        <div class="wf-actions">
          <button class="wf-btn" onclick={() => (wf.widenRestore = null)}>{t('wf.no')}</button>
          <button class="wf-btn danger" data-testid="wf:widening-restore-yes" onclick={() => void restore(wf.widenRestore!, true)}>{t('wf.widening.confirm')}</button>
        </div>
      </div>
    </Modal>
  {/if}

  {#if ed.widening}
    <Modal alert label={t('wf.widening.title')} onclose={() => (ed.widening = false)}>
      <div class="wf-dialog" data-testid="wf:widening">
        <h3>{t('wf.widening.title')}</h3>
        <p>{t('wf.widening.body')}</p>
        <div class="wf-actions">
          <button class="wf-btn" onclick={() => (ed.widening = false)}>{t('wf.no')}</button>
          <button class="wf-btn danger" data-testid="wf:widening-yes" onclick={() => void save(true)}>{t('wf.widening.confirm')}</button>
        </div>
      </div>
    </Modal>
  {/if}
  {#if dialog}
    <Modal alert={dialog === 'guard'} label={dialogLabel} onclose={closeDialog}>
      {#if dialog === 'run' && record}
        <RunDialog definition={record.definition} oncancel={() => (dialog = null)}
          onrun={(inputs, dry) => { dialog = null; void runNow(record.id, inputs, dry); }} />
      {:else if dialog === 'import'}
        <ImportDialog onclose={() => (dialog = null)} />
      {:else if dialog === 'new'}
        <form class="wf-dialog" data-testid="wf:new-form" onsubmit={(event) => { event.preventDefault(); void createNew(); }}>
          <h3>{t('wf.new')}</h3>
          <label><span class="lbl">{t('wf.name')}</span><input type="text" bind:value={newName} data-testid="wf:new-name" placeholder={t('wf.new.defaultName')} /></label>
          <label><span class="lbl">{t('wf.new.from')}</span>
            <select bind:value={newTemplate} data-testid="wf:new-template">
              <option value="">{t('wf.new.blank')}</option>
              {#each templates as item (item.id)}<option value={item.id}>{item.name}</option>{/each}
            </select></label>
          <div class="wf-actions">
            <button type="button" class="wf-btn" onclick={() => (dialog = null)}>{t('wf.close')}</button>
            <button type="submit" class="wf-btn primary" data-testid="wf:new-go">{t('wf.new.create')}</button>
          </div>
        </form>
      {:else if dialog === 'rename'}
        <form class="wf-dialog" data-testid="wf:rename-form" onsubmit={(event) => { event.preventDefault(); void rename(); }}>
          <h3>{t('wf.rename')}</h3>
          <label><span class="lbl">{t('wf.name')}</span><input type="text" bind:value={newName} data-testid="wf:rename-name" /></label>
          <div class="wf-actions">
            <button type="button" class="wf-btn" onclick={() => (dialog = null)}>{t('wf.close')}</button>
            <button type="submit" class="wf-btn primary" data-testid="wf:rename-go">{t('wf.save')}</button>
          </div>
        </form>
      {:else if dialog === 'extract'}
        <form class="wf-dialog" data-testid="wf:extract-form" onsubmit={(event) => { event.preventDefault(); void doExtract(); }}>
          <h3>{t('wf.extract')}</h3>
          <p class="muted">{t('wf.extract.help')}</p>
          <label><span class="lbl">{t('wf.name')}</span><input type="text" bind:value={groupName} data-testid="wf:extract-name" placeholder={t('wf.extract.defaultName')} /></label>
          <div class="wf-actions">
            <button type="button" class="wf-btn" onclick={() => (dialog = null)}>{t('wf.close')}</button>
            <button type="submit" class="wf-btn primary" data-testid="wf:extract-go">{t('wf.extract')}</button>
          </div>
        </form>
      {:else if dialog === 'shortcuts'}
        <div class="wf-dialog" data-testid="wf:shortcuts-dialog">
          <h3>{t('wf.shortcuts')}</h3>
          <dl class="wf-keys">
            <dt>Ctrl + S</dt><dd>{t('wf.save')}</dd>
            <dt>Ctrl + Z / Ctrl + Y</dt><dd>{t('wf.undo')} / {t('wf.redo')}</dd>
            <dt>Ctrl + C / Ctrl + V</dt><dd>{t('wf.copy')} / {t('wf.paste')}</dd>
            <dt>Ctrl + K</dt><dd>{t('wf.palette')}</dd>
            <dt>Supr / Retroceso</dt><dd>{t('wf.remove')}</dd>
            <dt>Mayús + {t('wf.drag')}</dt><dd>{t('wf.selectMany')}</dd>
            <dt>Enter / ↑ ↓ / Esc</dt><dd>{t('wf.palette')}</dd>
          </dl>
          <div class="wf-actions"><button class="wf-btn primary" onclick={() => (dialog = null)}>{t('wf.close')}</button></div>
        </div>
      {:else if dialog === 'guard'}
        <div class="wf-dialog" data-testid="wf:guard">
          <h3>{t('wf.guard.title')}</h3>
          <p>{t('wf.guard.body')}</p>
          <div class="wf-actions">
            <button class="wf-btn" onclick={() => { dialog = null; pendingGuard = null; }}>{t('wf.guard.cancel')}</button>
            <button class="wf-btn danger" data-testid="wf:guard-discard" onclick={() => { const go = pendingGuard; dialog = null; pendingGuard = null; stopEdit(); go?.(); }}>{t('wf.guard.discard')}</button>
            <button class="wf-btn primary" data-testid="wf:guard-save" onclick={async () => { const go = pendingGuard; dialog = null; pendingGuard = null; if (await saveAll()) { stopEdit(); go?.(); } }}>{t('wf.save')}</button>
          </div>
        </div>
      {/if}
    </Modal>
  {/if}
</div>

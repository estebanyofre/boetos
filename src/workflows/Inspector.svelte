<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import { connectionProblem, outputPorts, patchNode, patchTrigger, suggestions as suggest } from './edit';
  import { baseType } from './graph';
  import { ed, link, mutate, pin, rehearse, removeSelection, unlink, unpin } from './editor.svelte';
  import SchemaForm from './SchemaForm.svelte';
  import { wf } from './store.svelte';
  import { setEdgeWhen } from './edit';

  /** Inspector del nodo o disparador elegido: parámetros, ejecución, salida fijada, conexiones y ensayos. */
  let { id }: { id: string } = $props();

  const def = $derived(ed.def!);
  const isTrigger = $derived(id.startsWith('t:'));
  const node = $derived(isTrigger ? null : def.nodes.find((n) => n.id === id) ?? null);
  const trigger = $derived(isTrigger ? def.triggers.find((tr) => `t:${tr.id}` === id) ?? null : null);
  const kind = $derived(node?.type ?? trigger?.type ?? '');
  const spec = $derived(wf.catalog.get(baseType(kind)));
  const hints = $derived(suggest(def, isTrigger ? null : id));
  const triggerSpecs = $derived([...wf.catalog.values()].filter((s) => s.category === 'trigger'));
  const outgoing = $derived(def.edges.map((edge, index) => ({ edge, index })).filter((entry) => entry.edge.from === id));
  const targets = $derived(def.nodes.filter((n) => n.id !== id));
  const step = $derived(wf.runDetail?.steps.find((s) => s.node_id === id && s.path === id));
  let pinText = $state('');
  let pinBad = $state(false);
  let newTarget = $state('');
  let newPort = $state('out');

  $effect(() => {
    pinText = id in ed.pins ? JSON.stringify(ed.pins[id], null, 2) : '';
    pinBad = false;
    newTarget = '';
    newPort = 'out';
  });

  const ports = $derived(node ? outputPorts(def, id, wf.catalog) : ['out']);
  const problem = $derived(newTarget ? connectionProblem(def, id, newPort === 'out' ? null : newPort, newTarget, wf.catalog) : null);

  function applyPin() {
    try {
      pin(id, JSON.parse(pinText));
      pinBad = false;
    } catch {
      pinBad = true;
    }
  }

  function setRetry(patch: Partial<{ max: number; backoff: 'exponential' | 'fixed'; initial: string | null }>) {
    const current = node?.retry ?? { max: 0, backoff: 'exponential' as const, initial: null };
    const next = { ...current, ...patch };
    mutate((d) => patchNode(d, id, { retry: next.max > 0 ? next : null }));
  }
</script>

<section class="wf-inspector" aria-label={t('wf.inspector')} data-testid="wf:inspector">
  {#if node || trigger}
    <h3>{spec?.title ?? kind} <small>{node?.id ?? trigger?.id}</small></h3>
    {#if spec}<p class="muted">{spec.description}</p>{/if}

    {#if trigger}
      <label><span class="lbl">{t('wf.trigger.type')}</span>
        <select value={baseType(trigger.type)} onchange={(event) => mutate((d) => patchTrigger(d, trigger.id, { type: event.currentTarget.value, params: {} }))}>
          {#each triggerSpecs as option (option.type)}<option value={option.type}>{option.title}</option>{/each}
        </select></label>
    {/if}

    {#if spec}
      <SchemaForm schema={spec.params_schema as Record<string, unknown>} value={node?.params ?? trigger?.params}
        expressions={spec.expression_params} suggestions={hints}
        onchange={(next) => mutate((d) => (node ? patchNode(d, id, { params: next as never }) : patchTrigger(d, trigger!.id, { params: next })))} />
    {:else}
      <p class="wf-error" role="alert">{t('wf.unknownComponent')}</p>
    {/if}

    {#if node}
      <fieldset class="wf-group"><legend>{t('wf.execution')}</legend>
        <label><span class="lbl">{t('wf.timeout')}</span>
          <input type="text" placeholder="30s" value={node.timeout ?? ''} data-testid="wf:timeout"
            onchange={(event) => mutate((d) => patchNode(d, id, { timeout: event.currentTarget.value || null }))} /></label>
        <label><span class="lbl">{t('wf.retry.max')}</span>
          <input type="number" min="0" max="10" value={node.retry?.max ?? 0} data-testid="wf:retry-max"
            onchange={(event) => setRetry({ max: Math.max(0, Math.min(10, Number(event.currentTarget.value) || 0)) })} /></label>
        {#if node.retry}
          <label><span class="lbl">{t('wf.retry.backoff')}</span>
            <select value={node.retry.backoff} onchange={(event) => setRetry({ backoff: event.currentTarget.value as 'fixed' | 'exponential' })}>
              <option value="exponential">{t('wf.retry.exponential')}</option><option value="fixed">{t('wf.retry.fixed')}</option>
            </select></label>
          <label><span class="lbl">{t('wf.retry.initial')}</span>
            <input type="text" placeholder="1s" value={node.retry.initial ?? ''} onchange={(event) => setRetry({ initial: event.currentTarget.value || null })} /></label>
        {/if}
        <label><span class="lbl">{t('wf.onError')}</span>
          <select value={node.on_error} data-testid="wf:on-error" onchange={(event) => mutate((d) => patchNode(d, id, { on_error: event.currentTarget.value as 'fail' | 'continue' | 'route' }))}>
            {#each ['fail', 'continue', 'route'] as option (option)}<option value={option}>{t(`wf.onError.${option}` as MessageKey)}</option>{/each}
          </select></label>
        <label><span class="lbl">{t('wf.note')}</span>
          <input type="text" value={node.note ?? ''} onchange={(event) => mutate((d) => patchNode(d, id, { note: event.currentTarget.value || null }))} /></label>
      </fieldset>

      <fieldset class="wf-group"><legend>{t('wf.connections')}</legend>
        <ul class="wf-conns" data-testid="wf:conns">
          {#each outgoing as { edge, index } (index)}
            <li>
              <span>{edge.port ? `${edge.port} → ` : '→ '}{edge.to}</span>
              <select aria-label={t('wf.edge.when')} value={edge.when} onchange={(event) => mutate((d) => setEdgeWhen(d, index, event.currentTarget.value as 'success' | 'error' | 'always'))}>
                {#each ['success', 'error', 'always'] as option (option)}<option value={option}>{t(`wf.edge.${option}` as MessageKey)}</option>{/each}
              </select>
              <button class="wf-btn" aria-label={t('wf.remove')} onclick={() => unlink(id, edge.port, edge.to)}>×</button>
            </li>
          {:else}<li class="muted">{t('wf.noConnections')}</li>{/each}
        </ul>
        <div class="wf-addconn">
          <select aria-label={t('wf.connect.to')} bind:value={newTarget} data-testid="wf:connect-to">
            <option value="">{t('wf.connect.to')}</option>
            {#each targets as option (option.id)}<option value={option.id}>{option.id}</option>{/each}
          </select>
          {#if ports.length > 1}
            <select aria-label={t('wf.connect.port')} bind:value={newPort}>{#each ports as port (port)}<option>{port}</option>{/each}</select>
          {/if}
          <button class="wf-btn" disabled={!newTarget || !!problem} data-testid="wf:connect-go"
            onclick={() => { link(id, newPort === 'out' ? null : newPort, newTarget); newTarget = ''; }}>{t('wf.connect')}</button>
        </div>
        {#if problem}<small class="wf-error" role="alert">{t(problem as MessageKey)}</small>{/if}
      </fieldset>

      <fieldset class="wf-group"><legend>{t('wf.pin')}</legend>
        <p class="muted">{t('wf.pin.help')}</p>
        <textarea rows="3" spellcheck="false" bind:value={pinText} aria-label={t('wf.pin')} data-testid="wf:pin-text"></textarea>
        {#if pinBad}<small class="wf-error" role="alert">{t('wf.json.bad')}</small>{/if}
        <div class="wf-actions">
          <button class="wf-btn" disabled={!pinText.trim()} data-testid="wf:pin-set" onclick={applyPin}>{t('wf.pin.set')}</button>
          {#if step}<button class="wf-btn" data-testid="wf:pin-trace" onclick={() => pin(id, step.output)}>{t('wf.pin.fromTrace')}</button>{/if}
          {#if id in ed.pins}<button class="wf-btn" data-testid="wf:pin-clear" onclick={() => unpin(id)}>{t('wf.pin.clear')}</button>{/if}
        </div>
        {#if id in ed.pins}<p class="ok" role="status" data-testid="wf:pinned">{t('wf.pin.active')}</p>{/if}
      </fieldset>

      <div class="wf-actions">
        <button class="wf-btn" disabled={ed.busy} data-testid="wf:run-until" onclick={() => void rehearse({ until: id })}><Icon name="play" size={14} /> {t('wf.runUntil')}</button>
        <button class="wf-btn" disabled={ed.busy || !wf.runDetail} data-testid="wf:run-from" onclick={() => void rehearse({ from: id })}><Icon name="refresh" size={14} /> {t('wf.runFrom')}</button>
      </div>
    {/if}
    <button class="wf-btn danger" data-testid="wf:remove-node" onclick={removeSelection}><Icon name="trash" size={14} /> {t('wf.remove')}</button>
  {:else}
    <p class="muted">{t('wf.pick')}</p>
  {/if}
</section>

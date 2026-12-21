<script lang="ts">
  import PathInput from '../panel/PathInput.svelte';
  import { t, type MessageKey } from '../shared/i18n.svelte';
  import { inputRows, inputsSchema, type InputRow } from './edit';
  import { ed, mutate } from './editor.svelte';

  /** Datos del workflow entero: nombre, entradas, concurrencia y permisos declarados. */
  const def = $derived(ed.def!);
  const rows = $derived(inputRows(def));
  const modes = ['single', 'restart', 'queued', 'parallel'] as const;
  let newRead = $state('');
  let newWrite = $state('');

  const setRows = (next: InputRow[]) => mutate((d) => ({ ...d, inputs: inputsSchema(next) as never }));
  const patchRow = (index: number, patch: Partial<InputRow>) => setRows(rows.map((row, i) => (i === index ? { ...row, ...patch } : row)));
  const lines = (text: string) => text.split('\n').map((s) => s.trim()).filter(Boolean);
  const setPerm = (patch: Record<string, unknown>) => mutate((d) => ({ ...d, permissions: { ...d.permissions, ...patch } as never }));
  const fs = $derived(def.permissions.fs as unknown as { read: string[]; write: string[] });
  const clipboard = $derived({ read: false, write: false, ...def.permissions.clipboard });
</script>

<section class="wf-meta" aria-label={t('wf.meta')} data-testid="wf:meta">
  <label><span class="lbl">{t('wf.name')}</span>
    <input type="text" value={def.name} data-testid="wf:name" onchange={(event) => mutate((d) => ({ ...d, name: event.currentTarget.value }))} /></label>
  <label><span class="lbl">{t('wf.description')}</span>
    <textarea rows="2" value={def.description} onchange={(event) => mutate((d) => ({ ...d, description: event.currentTarget.value }))}></textarea></label>

  <fieldset class="wf-group"><legend>{t('wf.inputs')}</legend>
    {#each rows as row, index (index)}
      <div class="wf-inrow" data-testid="wf:input-row">
        <input type="text" aria-label={t('wf.input.name')} placeholder="nombre" value={row.name} onchange={(event) => patchRow(index, { name: event.currentTarget.value })} />
        <select aria-label={t('wf.input.type')} value={row.type} onchange={(event) => patchRow(index, { type: event.currentTarget.value })}>
          {#each ['string', 'number', 'integer', 'boolean'] as type (type)}<option>{type}</option>{/each}
        </select>
        <input type="text" aria-label={t('wf.input.default')} placeholder={t('wf.input.default')} value={row.default} onchange={(event) => patchRow(index, { default: event.currentTarget.value })} />
        <input type="text" aria-label={t('wf.description')} placeholder={t('wf.description')} value={row.description} onchange={(event) => patchRow(index, { description: event.currentTarget.value })} />
        <label class="inline"><input type="checkbox" checked={row.required} onchange={(event) => patchRow(index, { required: event.currentTarget.checked })} /><span>{t('wf.input.required')}</span></label>
        <button class="wf-btn" aria-label={t('wf.remove')} onclick={() => setRows(rows.filter((_, i) => i !== index))}>×</button>
      </div>
    {/each}
    <button class="wf-btn" data-testid="wf:input-add" onclick={() => setRows([...rows, { name: `entrada_${rows.length + 1}`, type: 'string', default: '', description: '', required: false }])}>{t('wf.add')}</button>
  </fieldset>

  <fieldset class="wf-group"><legend>{t('wf.concurrency')}</legend>
    <label><span class="lbl">{t('wf.concurrency.mode')}</span>
      <select value={def.concurrency.mode} data-testid="wf:concurrency" onchange={(event) => mutate((d) => ({ ...d, concurrency: { ...d.concurrency, mode: event.currentTarget.value as never } }))}>
        {#each modes as mode (mode)}<option value={mode}>{t(`wf.concurrency.${mode}` as MessageKey)}</option>{/each}
      </select></label>
    <label><span class="lbl">{t('wf.concurrency.max')}</span>
      <input type="number" min="1" max="16" value={def.concurrency.max} onchange={(event) => mutate((d) => ({ ...d, concurrency: { ...d.concurrency, max: Math.max(1, Number(event.currentTarget.value) || 1) } }))} /></label>
  </fieldset>

  <fieldset class="wf-group"><legend>{t('wf.perms')}</legend>
    <p class="muted">{t('wf.perms.help')}</p>
    <span class="lbl">{t('wf.perms.fsRead')}</span>
    <ul class="wf-list-field">{#each fs.read as path, index (index)}<li><code>{path}</code>
      <button class="wf-btn" aria-label={t('wf.remove')} onclick={() => setPerm({ fs: { ...fs, read: fs.read.filter((_, i) => i !== index) } })}>×</button></li>{/each}</ul>
    <PathInput bind:value={newRead} mode="folder" testid="wf-fs-read" placeholder={t('wf.perms.pathHint')} onblur={() => { if (newRead.trim()) { setPerm({ fs: { ...fs, read: [...fs.read, newRead.trim()] } }); newRead = ''; } }} />
    <span class="lbl">{t('wf.perms.fsWrite')}</span>
    <ul class="wf-list-field">{#each fs.write as path, index (index)}<li><code>{path}</code>
      <button class="wf-btn" aria-label={t('wf.remove')} onclick={() => setPerm({ fs: { ...fs, write: fs.write.filter((_, i) => i !== index) } })}>×</button></li>{/each}</ul>
    <PathInput bind:value={newWrite} mode="folder" testid="wf-fs-write" placeholder={t('wf.perms.pathHint')} onblur={() => { if (newWrite.trim()) { setPerm({ fs: { ...fs, write: [...fs.write, newWrite.trim()] } }); newWrite = ''; } }} />
    <label><span class="lbl">{t('wf.perms.net')}</span>
      <textarea rows="2" data-testid="wf:perm-net" value={def.permissions.net.join('\n')} onchange={(event) => setPerm({ net: lines(event.currentTarget.value) })}></textarea></label>
    <label><span class="lbl">{t('wf.perms.mcp')}</span>
      <textarea rows="2" value={def.permissions.mcp.join('\n')} onchange={(event) => setPerm({ mcp: lines(event.currentTarget.value) })}></textarea></label>
    <label><span class="lbl">{t('wf.perms.mcpResources')}</span>
      <textarea rows="2" data-testid="wf:perm-mcp-resources" value={(def.permissions.mcp_resources ?? []).join('\n')} onchange={(event) => setPerm({ mcp_resources: lines(event.currentTarget.value) })}></textarea></label>
    <label class="inline"><input type="checkbox" data-testid="wf:perm-clipboard-read" checked={clipboard.read}
      onchange={(event) => setPerm({ clipboard: { ...clipboard, read: event.currentTarget.checked } })} /><span>{t('wf.perms.clipboardRead')}</span></label>
    <label class="inline"><input type="checkbox" data-testid="wf:perm-clipboard-write" checked={clipboard.write}
      onchange={(event) => setPerm({ clipboard: { ...clipboard, write: event.currentTarget.checked } })} /><span>{t('wf.perms.clipboardWrite')}</span></label>
    <label><span class="lbl">{t('wf.perms.apps')}</span>
      <textarea rows="2" data-testid="wf:perm-apps" value={(def.permissions.apps ?? []).join('\n')} onchange={(event) => setPerm({ apps: lines(event.currentTarget.value) })}></textarea></label>
    <label><span class="lbl">{t('wf.budget')}</span>
      <input type="number" min="0" data-testid="wf:perm-llm" value={def.permissions.llm.max_tokens_per_run}
        onchange={(event) => setPerm({ llm: { ...def.permissions.llm, max_tokens_per_run: Math.max(0, Number(event.currentTarget.value) || 0) } })} /></label>
  </fieldset>
</section>

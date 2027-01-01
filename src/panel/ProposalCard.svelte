<script lang="ts">
  import Icon from '../shared/Icon.svelte';
  import { englishResult } from '../shared/host-results';
  import { locale, t } from '../shared/i18n.svelte';
  import type { ProposalBlock, ProposalButton, ProposalStatus } from '../shared/proposals';

  /**
   * Tarjeta de una propuesta del agente: qué quiere hacer, con qué riesgo, y los botones para
   * decidir. Los valores secretos se escriben acá y viajan solo al host (nunca al modelo).
   * `onresolve` devuelve `true` si la decisión salió; una vez resuelta la tarjeta queda de solo lectura.
   */
  let { block, status, disabled = false, onresolve }: {
    block: ProposalBlock;
    status?: ProposalStatus;
    disabled?: boolean;
    onresolve?: (decision: ProposalButton, secrets: Record<string, string>, assign: boolean) => Promise<boolean> | boolean;
  } = $props();

  let values = $state<Record<string, string>>({});
  let assign = $state(block.assign ?? false);
  /** Decisión en curso: lo aprobado se ejecuta antes de volver y puede tardar. */
  let busy = $state<ProposalButton>();
  const resolved = $derived(status?.status === 'resolved' ? status.resolution : undefined);
  const said = $derived(!resolved ? '' : locale.lang === 'en' ? englishResult(resolved.text) : resolved.text);
  /** Datos que el host escribió para el agente en español: se guardan plegados, no como si fueran el resultado. */
  const raw = $derived(locale.lang === 'en' && !!said.trim() && said === resolved?.text);
  const missing = $derived(block.secrets.some((name) => !values[name]?.trim()));

  async function decide(decision: ProposalButton) {
    if (busy || disabled || !onresolve) return;
    busy = decision;
    try { await onresolve(decision, values, assign); } finally { busy = undefined; }
  }
</script>

<section class="pcard" class:done={!!resolved} data-testid="proposal:card" data-kind={block.kind}>
  <header>
    <Icon name={block.kind.startsWith('mcp') ? 'terminal' : block.kind === 'workflow' ? 'workflow' : block.kind === 'action' || ['computer', 'contact', 'browser', 'login'].includes(block.kind) ? 'shield' : 'settings'} size={14} />
    <strong>{block.title}</strong>
  </header>
  <dl>
    {#each block.rows as row, index (index)}
      <dt>{row.label}</dt><dd>{row.value}</dd>
    {/each}
  </dl>
  {#if block.warning}<p class="warn" role="note">{block.warning}</p>{/if}
  {#if !resolved}
    {#each block.secrets as name (name)}
      <label class="secret">
        <span>{block.kind === 'login' ? name : t('proposal.secret', { name })}</span>
        <input type={name === 'usuario' || name === 'user' ? 'text' : 'password'} autocomplete="off" spellcheck="false" maxlength="4096" bind:value={values[name]} data-testid="proposal:secret" />
      </label>
    {/each}
    {#if block.assign !== null}
      <label class="check"><input type="checkbox" bind:checked={assign} data-testid="proposal:assign" /> {t('proposal.assign')}</label>
    {/if}
    <div class="actions">
      {#each block.buttons as button (button)}
        <button type="button" class:primary={button !== 'reject'} disabled={!!busy || disabled || !onresolve || (button !== 'reject' && missing)}
          data-testid={`proposal:${button}`} onclick={() => decide(button)}>{t(`proposal.${button}`)}</button>
      {/each}
      {#if busy && busy !== 'reject'}<span class="state" role="status">{t('proposal.working')}</span>{/if}
    </div>
  {:else}
    <p class="state" class:fail={!resolved.ok && !resolved.stopped} data-testid="proposal:state">{resolved.stopped ? t('proposal.stopped') : resolved.ok ? t(`proposal.done.${resolved.decision}`) : t('proposal.failed')}{raw ? '' : ` — ${said}`}</p>
    {#if raw}<details class="raw" data-testid="proposal:raw"><summary>{t('proposal.raw')}</summary><p class="state">{said}</p></details>{/if}
  {/if}
</section>

<style>
  .pcard { width: 560px; max-width: 100%; margin: 6px 0 2px; padding: 12px 14px; display: grid; gap: 8px; white-space: normal; background: var(--field); border: 1px solid color-mix(in srgb, var(--aqua) 28%, var(--line)); border-radius: 16px; }
  .pcard.done { border-color: var(--line); }
  header { display: flex; align-items: center; gap: 8px; color: var(--aqua); }
  header strong { color: var(--ink); font-size: .92rem; overflow-wrap: anywhere; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 3px 12px; margin: 0; font-size: .84rem; }
  dt { color: var(--muted); }
  dd { margin: 0; min-width: 0; max-height: 14em; overflow: auto; overflow-wrap: anywhere; white-space: pre-wrap; font-family: var(--mono, ui-monospace, monospace); }
  /* La barra se ve siempre: lo que no entra no puede pasar por completo. */
  dd, .state { scrollbar-width: thin; scrollbar-color: var(--aqua) transparent; }
  .warn { margin: 0; padding: 6px 10px; font-size: .82rem; color: var(--ink); background: color-mix(in srgb, var(--warn, #e0a030) 16%, transparent); border-left: 3px solid var(--warn, #e0a030); border-radius: 6px; }
  .secret { display: grid; gap: 3px; font-size: .82rem; color: var(--muted); }
  .secret input { padding: 6px 8px; color: var(--ink); background: var(--base); border: 1px solid var(--line); border-radius: 8px; }
  .check { display: flex; align-items: center; gap: 8px; font-size: .84rem; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .actions button { padding: 6px 14px; color: var(--ink); background: var(--raised); border: 1px solid var(--line); border-radius: 10px; }
  .actions button.primary { color: var(--accent-ink); background: var(--aqua); border-color: transparent; font-weight: 600; }
  .actions button:disabled { opacity: .5; }
  .state { margin: 0; max-height: 14em; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; font-size: .82rem; color: var(--muted); }
  .raw { font-size: .82rem; color: var(--muted); }
  .state.fail { color: var(--danger, #e06060); }
</style>

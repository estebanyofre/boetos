<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../shared/i18n.svelte';
  import type { ChatMemoryView, LessonView } from '../shared/ipc.generated';
  import ChipDialog from './ChipDialog.svelte';

  /** Qué recuerda Boetos de este chat: si puede usarlo en otros, su resumen y lo que aprendió. */
  let { conversationId }: { conversationId: string } = $props();
  let info = $state<ChatMemoryView | null>(null);
  let busy = $state(false);
  let error = $state(false);
  let learning = $state(false);
  let learned = $state<'' | 'saved' | 'nothing' | 'external' | 'failed'>('');

  /** Lee la opción y el último resumen guardado cada vez que se abre la ventana. */
  async function load() {
    if (busy) return;
    busy = true;
    error = false;
    try {
      info = await invoke<ChatMemoryView>('get_chat_memory', { conversationId });
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }

  /** Excluye el chat o lo vuelve a incluir; la casilla cambia recién cuando quedó guardado. */
  async function change(input: HTMLInputElement) {
    if (!info) return;
    const excluded = input.checked;
    input.checked = info.excluded;
    busy = true;
    error = false;
    try {
      await invoke('set_chat_memory_excluded', { conversationId, excluded });
      info.excluded = excluded;
    } catch {
      error = true;
    } finally {
      busy = false;
    }
  }

  /** Pide una lección de este chat; si sale una, aparece como tarjeta en la conversación. */
  async function learn() {
    learning = true;
    learned = '';
    try {
      const view = await invoke<LessonView>('lessons', { request: { op: 'learn', conversation_id: conversationId } });
      learned = (view.result ?? 'failed') as typeof learned;
    } catch {
      learned = 'failed';
    } finally {
      learning = false;
    }
  }
</script>

<ChipDialog icon="memory" label={t('chatMemory.chip')} title={t('chatMemory.options')} help={t('chatMemory.about')}
  testid="chat-memory" onopen={() => void load()}>
  <section>
    <label class="check-label">
      <input type="checkbox" checked={info?.excluded ?? false} disabled={busy || !info} aria-describedby="chat-memory-exclude-help"
        onchange={(event) => void change(event.currentTarget)} />
      {t('chatMemory.exclude')}
    </label>
    <p id="chat-memory-exclude-help" class="hint">{t('chatMemory.excludeHelp')}</p>
  </section>
  <section>
    <h2>{t('chatMemory.summary')}</h2>
    {#if info?.summary}<p class="summary">{info.summary}</p>{:else if info}<p class="hint">{t('chatMemory.noSummary')}</p>{/if}
  </section>
  <section>
    <h2>{t('lesson.button')}</h2>
    <p class="hint">{t('lesson.about')}</p>
    <div class="learn">
      <button type="button" class="secondary" disabled={learning} onclick={() => void learn()}>{t(learning ? 'lesson.working' : 'lesson.look')}</button>
      <span role="status">{learned ? t(`lesson.result.${learned}`) : ''}</span>
    </div>
  </section>
  {#if error}<p class="error" role="alert">{t('chatMemory.error')}</p>{/if}
</ChipDialog>

<style>
  section + section { margin-top: 14px; padding-top: 14px; border-top: 1px solid var(--line); }
  h2 { margin: 0 0 4px; font-size: .92rem; }
  p { margin: 0; }
  .hint { font-size: .82rem; color: var(--muted); }
  .check-label + .hint { margin: 4px 0 0 22px; }
  .summary { max-height: 12em; overflow-y: auto; white-space: pre-wrap; font-size: .86rem; }
  .learn { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; margin-top: 8px; font-size: .84rem; }
  .error { margin-top: 12px; color: #ffdc91; }
</style>

<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import BriefingCards from '../shared/BriefingCards.svelte';
  import LessonCard from './LessonCard.svelte';
  import Widget from '../shared/Widget.svelte';
  import { MAX_WIDGETS, type Widget as WidgetData } from '../shared/widgets';
  import Icon from '../shared/Icon.svelte';
  import Markdown from '../shared/Markdown.svelte';
  import WebSources from '../shared/WebSources.svelte';
  import ChatMemorySources from '../shared/ChatMemorySources.svelte';
  import { splitBlocks, type AnswerBlock, type BlockStatus, type BriefingCard, type Lesson, type ChatMemorySource, type QuestionBlock } from '../shared/questions';
  import type { ChangeBlock, FilesBlock, ProposalBlock, ProposalButton, ProposalStatus } from '../shared/proposals';
  import ProposalCard from './ProposalCard.svelte';
  import WorkflowProposalCard from './WorkflowProposalCard.svelte';
  import ChangeCard from './ChangeCard.svelte';
  import FilesCard from './FilesCard.svelte';
  import { splitToolNotes, type Segment } from '../shared/tool-notes';
  import QuestionFlow from './QuestionFlow.svelte';
  import { t } from '../shared/i18n.svelte';

  /**
   * Mensaje del agente: su texto en Markdown, aparte las herramientas que usó y, si preguntó,
   * el bloque de preguntas interactivo. `statusOf` dice si un bloque ya se respondió o se
   * descartó; `onanswer` envía las respuestas (devuelve `true` si salieron); `running` marca
   * el borrador en vivo: sus preguntas esperan a que termine, sus tarjetas ya se pueden decidir.
   */
  let { source, running = false, statusOf, onanswer, proposalOf, onresolve, onundo, oncapture, onmemory, onfollow, onpropose }: {
    source: string;
    running?: boolean;
    statusOf?: (blockId: string) => BlockStatus | undefined;
    onanswer?: (answers: AnswerBlock) => Promise<boolean> | boolean;
    /** Estado de una propuesta del agente y cómo decidirla / deshacer un cambio. */
    proposalOf?: (id: string) => ProposalStatus | undefined;
    onresolve?: (block: ProposalBlock, decision: ProposalButton, secrets: Record<string, string>, assign: boolean) => Promise<boolean> | boolean;
    onundo?: (changeId: string) => Promise<boolean> | boolean;
    /** El agente pide ver la pantalla: solo se captura si la persona toca el botón. */
    oncapture?: () => void;
    onmemory?: (chat: string, message: string) => void;
    /** Seguir la conversación desde una tarjeta del resumen. */
    onfollow?: (title: string) => void;
    /** Un componente propone un mensaje: queda escrito, lo envía la persona. */
    onpropose?: (message: string) => void;
  } = $props();

  type Part = Segment | { kind: 'questions'; block: QuestionBlock } | { kind: 'proposal'; block: ProposalBlock } | { kind: 'change'; block: ChangeBlock } | { kind: 'files'; block: FilesBlock } | { kind: 'capture'; reason: string } | { kind: 'briefing'; cards: BriefingCard[]; tokens: number } | { kind: 'lesson'; lesson: Lesson } | { kind: 'widget'; widget: WidgetData | null; source: string } | { kind: 'sources'; urls: string[] } | { kind: 'chat-memory'; sources: ChatMemorySource[] };
  const segments = $derived(splitBlocks(source).flatMap((part): Part[] =>
    typeof part === 'string' ? splitToolNotes(part) : part.kind !== 'answers' && part.kind !== 'resolution' ? [part] : []));
  /** Índice del primer bloque que ya no se dibuja: como mucho `MAX_WIDGETS` por mensaje. */
  const widgetLimit = $derived.by(() => {
    const found = segments.flatMap((segment, index) => (segment.kind === 'widget' ? [index] : []));
    return found[MAX_WIDGETS] ?? segments.length;
  });
</script>

{#each segments as segment, index (index)}
  {#if segment.kind === 'tool'}
    <div class="tool-note" data-testid="tool-note" role="note">
      <Icon name={running && index === segments.length - 1 ? 'bolt' : 'terminal'} size={14} />
      <span>{segment.label}</span>
    </div>
  {:else if segment.kind === 'questions'}
    <QuestionFlow block={segment.block} status={statusOf?.(segment.block.id)} disabled={running || !onanswer} onsubmit={onanswer} />
  {:else if segment.kind === 'proposal' && segment.block.kind === 'workflow'}
    <WorkflowProposalCard block={segment.block} status={proposalOf?.(segment.block.id)}
      onresolve={onresolve ? (d, s, a) => onresolve(segment.block, d, s, a) : undefined} />
  {:else if segment.kind === 'proposal'}
    <ProposalCard block={segment.block} status={proposalOf?.(segment.block.id)}
      onresolve={onresolve ? (d, s, a) => onresolve(segment.block, d, s, a) : undefined} />
  {:else if segment.kind === 'widget' && segment.widget && index < widgetLimit}
    <svelte:boundary>
      <Widget widget={segment.widget} labels={{ agent: t('widget.agent'), use: t('widget.use') }} onpropose={running ? undefined : onpropose} />
      {#snippet failed()}<p role="alert">{t('widget.failed')}</p><pre>{segment.source}</pre>{/snippet}
    </svelte:boundary>
  {:else if segment.kind === 'widget'}
    <p class="widget-failed" role="note">{t('widget.failed')}</p>
    <pre class="widget-source">{segment.source}</pre>
  {:else if segment.kind === 'lesson'}
    <LessonCard lesson={segment.lesson} />
  {:else if segment.kind === 'briefing'}
    <BriefingCards cards={segment.cards} tokens={segment.tokens}
      labels={{ useful: t('briefing.useful'), useless: t('briefing.useless'), follow: t('briefing.follow'), open: t('briefing.open'), tokens: t('briefing.used') }}
      onreact={(topic, liked) => void invoke('briefing', { request: { op: 'react', topic, liked } }).catch(() => {})}
      {onfollow} onopen={onmemory ? (chat) => onmemory(chat, '') : undefined} />
  {:else if segment.kind === 'capture'}
    <div class="capture-request" data-testid="panel:capture-request">
      <p><strong>{t('capture.request')}</strong> {segment.reason}</p>
      <button type="button" class="reply-version" disabled={running || !oncapture} onclick={oncapture}>{t('capture.button')}</button>
    </div>
  {:else if segment.kind === 'files'}
    <FilesCard block={segment.block} />
  {:else if segment.kind === 'change'}
    <ChangeCard block={segment.block} onundo={running ? undefined : onundo} />
  {:else if segment.kind === 'sources'}
    <WebSources urls={segment.urls} title={t('web.sources')} />
  {:else if segment.kind === 'chat-memory'}
    <ChatMemorySources sources={segment.sources} label={t('chatMemory.sources')}
      external={t('chatMemory.external')} unknownDate={t('chatMemory.unknownDate')} onopen={onmemory} />
  {:else}
    <div class="md"><Markdown source={segment.text} copyCode={!running}/></div>
  {/if}
{/each}

<style>
  .widget-source { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 12rem; overflow: auto; }
  .capture-request { margin: 6px 0; padding: 8px 10px; border: 1px solid var(--line); border-radius: 10px; }
  .capture-request p { margin: 0 0 6px; }
  .tool-note { display: inline-flex; align-items: center; gap: 6px; max-width: 100%; margin: 4px 0; padding: 3px 10px 3px 8px; color: var(--muted); font-size: .78rem; line-height: 1.3; background: rgba(120, 220, 230, .08); border: 1px solid rgba(120, 220, 230, .22); border-radius: 999px; user-select: none; }
  .tool-note span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tool-note :global(svg) { flex: none; color: var(--aqua); }
</style>

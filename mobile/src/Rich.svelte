<script lang="ts">
  /**
   * Un mensaje como lo muestra el panel: Markdown, herramientas usadas, preguntas y tarjetas.
   * La interpretación y el Markdown son los del escritorio; acá solo cambian los controles.
   */
  import Btn from '../../src/shared/Btn.svelte';
  import Markdown from '../../src/shared/Markdown.svelte';
  import BriefingCards from '../../src/shared/BriefingCards.svelte';
  import Widget from '../../src/shared/Widget.svelte';
  import WebSources from '../../src/shared/WebSources.svelte';
  import ChatMemorySources from '../../src/shared/ChatMemorySources.svelte';
  import type { ProposalStatus } from '../../src/shared/proposals';
  import {
    answersMessage, buildAnswers, isAnswered, splitBlocks, splitImages,
    type BlockStatus, type Pick, type QuestionBlock,
  } from '../../src/shared/questions';
  import { splitToolNotes } from '../../src/shared/tool-notes';
  import { phoneDecidable } from './state.ts';
  import { t } from './texts.ts';

  let { content, proposals, questions, showSources = false, onanswer, ondecide, onmemory, onpropose }: {
    content: string;
    proposals: Map<string, ProposalStatus>;
    questions: Map<string, BlockStatus>;
    /** Solo los mensajes y borradores del anfitrión muestran fuentes verificadas. */
    showSources?: boolean;
    /** Ausente si no se puede contestar desde acá. */
    onanswer?: (message: string) => void;
    /** Ausente si no se puede decidir desde acá. */
    ondecide?: (card: string, decision: 'once' | 'reject') => void;
    onmemory?: (conversation: string, message: string) => void;
    onpropose?: (message: string) => void;
  } = $props();

  let picks = $state<Record<string, Pick>>({});
  const sent = $derived(splitImages(content));

  function toggle(question: string, option: string, multiple: boolean) {
    const pick = (picks[question] ??= { ids: [], other: '' });
    if (pick.ids.includes(option)) pick.ids = pick.ids.filter((id) => id !== option);
    else pick.ids = multiple ? [...pick.ids, option] : [option];
  }

  function answer(block: QuestionBlock) {
    onanswer?.(answersMessage(buildAnswers(block, $state.snapshot(picks))));
  }
</script>

{#if sent.images.length}<p class="muted">{t('imagesAttached')} ({sent.images.length})</p>{/if}
{#each splitBlocks(sent.text) as segment, index (index)}
  {#if typeof segment === 'string'}
    {#each splitToolNotes(segment) as part, i (i)}
      {#if part.kind === 'tool'}<p class="tool">⚙ {part.label}</p>{:else}<Markdown source={part.text} />{/if}
    {/each}
  {:else if segment.kind === 'questions'}
    {const status = $derived(questions.get(segment.block.id)?.status ?? 'pending')}
    <div class="card">
      {#each segment.block.questions as question (question.id)}
        <fieldset disabled={status !== 'pending' || !onanswer}>
          <legend>{question.question}</legend>
          {#if question.description}<p class="muted">{question.description}</p>{/if}
          {#each question.options as option (option.id)}
            {const picked = $derived(picks[question.id]?.ids.includes(option.id) ?? false)}
            <label class="option">
              <input type={question.multiple ? 'checkbox' : 'radio'} checked={picked}
                onclick={() => toggle(question.id, option.id, question.multiple)} />
              <span>{option.free ? t('other') : option.label}{#if option.description}<small>{option.description}</small>{/if}</span>
            </label>
            {#if option.free && picked}
              <input class="free" type="text" aria-label={t('other')} value={picks[question.id].other}
                oninput={(event) => { picks[question.id].other = event.currentTarget.value; }} />
            {/if}
          {/each}
        </fieldset>
      {/each}
      {#if status === 'pending' && onanswer}
        <Btn icon="send" label={t('answer')} variant="solid" size={22}
          disabled={!segment.block.questions.every((question) => isAnswered(picks[question.id]))}
          onclick={() => answer(segment.block)} />
      {:else}
        <p class="muted">{t(status === 'answered' ? 'answered' : status === 'dismissed' ? 'dismissed' : 'answerOnComputer')}</p>
      {/if}
    </div>
  {:else if segment.kind === 'proposal'}
    {const status = $derived(proposals.get(segment.block.id))}
    {const decidable = $derived(status?.status !== 'resolved' && !!ondecide && phoneDecidable(segment.block))}
    <div class="card">
      <strong>{segment.block.title}</strong>
      {#each segment.block.rows as row, r (r)}<p class="row-line"><span class="muted">{row.label}:</span> <span class="proposal-value">{row.value}</span></p>{/each}
      {#if segment.block.warning}<p class="error">{segment.block.warning}</p>{/if}
      {#if decidable}
        <div class="decide">
          <Btn icon="check" label={t('allow')} variant="solid" size={22}
            onclick={() => ondecide?.(segment.block.id, 'once')} />
          <Btn icon="close" label={t('reject')} variant="danger" size={22}
            onclick={() => ondecide?.(segment.block.id, 'reject')} />
        </div>
      {:else}
        <p class="muted">{status?.status === 'resolved' ? status.resolution.text : t('decideOnComputer')}</p>
      {/if}
    </div>
  {:else if segment.kind === 'change'}
    <div class="card">
      <strong>{segment.block.title}</strong>
      <p class="row-line">{segment.block.from} → {segment.block.to}</p>
    </div>
  {:else if segment.kind === 'widget' && segment.widget}
    <Widget widget={segment.widget} labels={{ agent: t('widget.agent'), use: t('widget.use') }} {onpropose} />
  {:else if segment.kind === 'widget'}
    <p class="muted">{t('widget.failed')}</p>
    <pre class="proposal-value">{segment.source}</pre>
  {:else if segment.kind === 'lesson'}
    <div class="card"><strong>{segment.lesson.name}</strong><p class="row-line">{segment.lesson.instructions}</p></div>
  {:else if segment.kind === 'briefing'}
    <BriefingCards cards={segment.cards} tokens={segment.tokens} onopen={onmemory ? (chat) => onmemory(chat, '') : undefined}
      labels={{ useful: t('briefing.useful'), useless: t('briefing.useless'), follow: t('briefing.follow'), open: t('briefing.open'), tokens: t('briefing.used') }} />
  {:else if segment.kind === 'capture'}
    <div class="card"><strong>{segment.reason}</strong><p class="muted">{t('captureOnComputer')}</p></div>
  {:else if segment.kind === 'sources'}
    {#if showSources}<WebSources urls={segment.urls} title={t('web.sources')} />{/if}
  {:else if segment.kind === 'chat-memory'}
    {#if showSources}
      <ChatMemorySources sources={segment.sources} label={t('chatMemory.sources')} external={t('chatMemory.external')}
        unknownDate={t('chatMemory.unknownDate')} onopen={onmemory} />
    {/if}
  {:else if segment.kind === 'files'}
    <div class="card">
      {#each segment.block.files as file (file.path)}<p class="row-line">{file.path}{file.folder ? '/' : ''}</p>{/each}
      {#if segment.block.more}<p class="muted">+{segment.block.more}</p>{/if}
      <p class="muted">{t('filesOnComputer')}</p>
    </div>
  {:else if segment.kind === 'resolution'}
    <p class="muted">{segment.resolution.text}</p>
  {:else}
    {#each segment.answers.answers as item (item.id)}
      <p class="row-line"><span class="muted">{item.question}</span><br />{[...item.selected, item.other].filter(Boolean).join(', ')}</p>
    {/each}
  {/if}
{/each}

<style>
  .proposal-value { white-space: pre-wrap; overflow-wrap: anywhere; }
</style>

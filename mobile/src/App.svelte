<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { onBackButtonPress } from '@tauri-apps/api/app';
  import { cancel as cancelScan, checkPermissions, Format, requestPermissions, scan } from '@tauri-apps/plugin-barcode-scanner';
  import { blocksAsText, blockStatuses, proposalStatuses } from '../../src/shared/questions';
  import AppMark from '../../src/shared/AppMark.svelte';
  import Btn from '../../src/shared/Btn.svelte';
  import Rich from './Rich.svelte';
  import * as conversation from './state.ts';
  import type { Message, Progress } from './state.ts';
  import { errorText, language, t } from './texts.ts';

  interface Chat { id: string; title: string; writable: boolean }

  let screen = $state<'locked' | 'unpaired' | 'scanning' | 'pairing' | 'chats' | 'chat'>('locked');
  let error = $state('');
  let busy = $state(false);
  let code = $state('');
  let chats = $state<Chat[]>([]);
  let current = $state(conversation.open(null));
  let writable = $state(true);
  let earlier = $state(false);
  let text = $state('');
  let log = $state<HTMLElement>();
  let listening = $state(false);
  /** Id del mensaje que se está leyendo. */
  let speaking = $state<string | null>(null);
  let readReplies = $state(localStorage.getItem('readReplies') === 'true');
  let handsFree = $state(localStorage.getItem('handsFree') === 'true');
  const proposals = $derived(proposalStatuses(current.messages));
  const questions = $derived(blockStatuses(current.messages));
  /** Cambia al bloquear o salir de un chat: lo que llegue tarde se ignora. */
  let generation = 0;
  let hiddenAt: number | null = null;

  async function scrollDown() {
    await tick();
    log?.scrollTo(0, log.scrollHeight);
  }

  /** Lee un mensaje; devuelve si llegó al final sin que lo cortaran. */
  async function read(message: Message): Promise<boolean> {
    const content = conversation.speakable(blocksAsText(message.content));
    if (!content) return true;
    speaking = message.id;
    try {
      return await invoke<boolean>('speak', { language: navigator.language, text: content });
    } catch (failure) {
      error = errorText(failure);
      return false;
    } finally {
      if (speaking === message.id) speaking = null;
    }
  }

  async function stopVoice() {
    speaking = null;
    await Promise.all([invoke('stop_listening'), invoke('stop_speaking')]).catch(() => {});
  }

  /** Dicta al cuadro de texto; en manos libres, lo dicho se envía solo. */
  async function dictate() {
    if (listening) {
      await invoke('stop_listening').catch(() => {});
      return;
    }
    const mine = generation;
    listening = true;
    error = '';
    await invoke('stop_speaking').catch(() => {});
    const before = text;
    const partial = new Channel<{ text: string }>();
    partial.onmessage = (heard) => {
      if (listening && mine === generation) text = conversation.dictated(before, heard.text);
    };
    let heard = '';
    try {
      heard = await invoke<string>('listen', { language: navigator.language, partial });
    } catch (failure) {
      if (mine === generation) error = errorText(failure);
    }
    listening = false;
    if (mine !== generation) return;
    text = conversation.dictated(before, heard);
    // Un silencio corta la conversación manos libres: no se envía lo que ya estaba escrito.
    if (handsFree && heard.trim()) await send();
  }

  function remember(key: 'readReplies' | 'handsFree', value: boolean) {
    localStorage.setItem(key, String(value));
    if (!value) void stopVoice();
  }

  async function unlock() {
    if (busy) return;
    busy = true;
    error = '';
    try {
      const paired = await invoke<boolean>('unlock', { title: t('unlock') });
      if (paired) await showChats();
      else screen = 'unpaired';
    } catch (failure) {
      error = errorText(failure);
    }
    busy = false;
  }

  async function lock() {
    generation++;
    void stopVoice();
    screen = 'locked';
    chats = [];
    current = conversation.open(null);
    text = code = error = '';
    await invoke('lock');
  }

  async function showChats() {
    const mine = ++generation;
    void stopVoice();
    screen = 'chats';
    error = '';
    try {
      const list = await invoke<Chat[]>('chats');
      if (mine === generation) chats = list;
    } catch (failure) {
      if (mine === generation) error = errorText(failure);
    }
  }

  async function load(chat: string, mine: number) {
    const [messages, more] = await invoke<[Message[], boolean]>('messages', { chat });
    if (mine !== generation) return;
    current = conversation.open(chat, messages);
    earlier = more;
    await scrollDown();
  }

  async function openChat(chat: Chat | null) {
    const mine = ++generation;
    screen = 'chat';
    error = text = '';
    earlier = false;
    writable = chat?.writable ?? true;
    current = conversation.open(chat?.id ?? null);
    if (!chat) return;
    try {
      await load(chat.id, mine);
    } catch (failure) {
      if (mine === generation) error = errorText(failure);
    }
  }

  /** Envía lo escrito o, si viene `answers`, las respuestas a unas preguntas. */
  async function send(answers?: string) {
    const content = answers ?? text.trim();
    if (!content || current.sending) return;
    const mine = generation;
    error = '';
    if (!answers) text = '';
    let accepted = false;
    current = conversation.start(current);
    const channel = new Channel<Progress>();
    channel.onmessage = (event) => {
      if (mine !== generation) return;
      if (event.kind === 'accepted') accepted = true;
      current = conversation.progress(current, event);
      void scrollDown();
    };
    try {
      const reply = await invoke<Message>('send', { chat: current.chat, text: content, progress: channel });
      if (mine !== generation) return;
      current = conversation.done(current, reply);
      await scrollDown();
      if ((readReplies || handsFree) && document.visibilityState === 'visible') {
        const finished = await read(reply);
        if (finished && handsFree && mine === generation && writable) void dictate();
      }
    } catch (failure) {
      if (mine !== generation) return;
      current = conversation.failed(current);
      // Lo que la PC no guardó vuelve al cuadro de texto.
      error = errorText(failure);
      // Lo que la PC no guardó vuelve al cuadro de texto; si lo guardó, pudo terminar la
      // respuesta aunque se haya cortado la conexión.
      if (!accepted && !answers) text = content;
      else if (current.chat) await load(current.chat, mine).catch(() => {});
    }
  }

  async function stop() {
    if (current.chat) await invoke('cancel', { chat: current.chat }).catch((failure) => { error = errorText(failure); });
  }

  /** La cámara se ve detrás de la página, que queda transparente mientras tanto. */
  async function pair() {
    error = '';
    try {
      let permission = await checkPermissions();
      if (permission !== 'granted') permission = await requestPermissions();
      if (permission !== 'granted') {
        error = errorText('camera');
        return;
      }
      screen = 'scanning';
      const found = await scan({ windowed: true, formats: [Format.QRCode] });
      if (screen !== 'scanning') return;
      code = await invoke<string>('prepare_pairing', { qr: found.content });
      screen = 'pairing';
      await invoke('confirm_pairing', { name: deviceName(), title: t('unlock') });
      await showChats();
    } catch (failure) {
      // Cancelar la lectura también termina acá: no es un error.
      if (screen === 'scanning' || screen === 'pairing') {
        screen = 'unpaired';
        error = errorText(failure);
      }
    }
  }

  async function stopScanning() {
    screen = 'unpaired';
    await cancelScan().catch(() => {});
  }

  function deviceName() {
    const model = navigator.userAgent.match(/Android [^;]+; ([^;)]+)/)?.[1]?.replace(/ Build.*/, '');
    return model && model !== 'K' ? model : 'Android';
  }

  async function forget() {
    if (!window.confirm(t('forgetAsk'))) return;
    await invoke('forget');
    generation++;
    chats = [];
    screen = 'unpaired';
  }

  $effect(() => {
    document.documentElement.classList.toggle('scanning', screen === 'scanning');
  });

  // Escuchar el botón atrás le quita a Android el salir de la app: solo donde hay a dónde volver.
  const canGoBack = $derived(screen === 'chat' || screen === 'scanning');
  $effect(() => {
    if (!canGoBack) return;
    const back = onBackButtonPress(() => {
      if (screen === 'chat') void showChats();
      else void stopScanning();
    });
    return () => void back.then((listener) => listener.unregister());
  });

  async function visibility() {
    if (document.visibilityState === 'hidden') {
      hiddenAt = Date.now();
      void stopVoice();
      return;
    }
    const lockNow = conversation.mustLock(hiddenAt, Date.now());
    hiddenAt = null;
    if (screen === 'locked') return;
    if (lockNow) {
      await lock();
      await unlock();
    } else if (screen === 'chat' && current.chat && !current.sending) {
      await load(current.chat, generation).catch(() => {});
    }
  }

  onMount(() => {
    document.documentElement.lang = language;
    void unlock();
  });
</script>

<svelte:document onvisibilitychange={visibility} />

<main>
  {#if screen === 'locked'}
    <section class="center">
      <AppMark size={96} />
      <h1>Boetos</h1>
      <p>{t('locked')}</p>
      <Btn icon="shield" label={t('unlock')} variant="solid" size={34} disabled={busy} onclick={unlock} />
    </section>
  {:else if screen === 'unpaired'}
    <section class="center">
      <AppMark size={96} />
      <h1>Boetos</h1>
      <p>{t('lead')}</p>
      <Btn icon="qr" label={t('scan')} variant="solid" size={34} onclick={pair} />
    </section>
  {:else if screen === 'scanning'}
    <section class="frame">
      <Btn icon="close" label={t('cancel')} variant="solid" size={28} onclick={stopScanning} />
    </section>
  {:else if screen === 'pairing'}
    <section class="center">
      <p class="code">{code}</p>
      <p>{t('compare')}</p>
      <p class="muted" role="status">{t('waiting')}</p>
    </section>
  {:else if screen === 'chats'}
    <header>
      <h1>{t('chats')}</h1>
      <Btn icon="refresh" label={t('refresh')} variant="outline" size={22} onclick={showChats} />
      <Btn icon="trash" label={t('forget')} variant="danger" size={22} onclick={forget} />
    </header>
    <div class="scroll">
      <Btn icon="plus" label={t('newChat')} variant="solid" size={24} onclick={() => openChat(null)} />
      {#each chats as chat (chat.id)}
        <button class="row" onclick={() => openChat(chat)}>{chat.title}</button>
      {:else}
        {#if !error}<p class="muted">{t('noChats')}</p>{/if}
      {/each}
    </div>
  {:else}
    <header>
      <Btn icon="back" label={t('back')} variant="outline" size={22} onclick={showChats} />
      <h1>{chats.find((chat) => chat.id === current.chat)?.title ?? t('newChat')}</h1>
      {#if current.chat && !current.sending}
        <Btn icon="refresh" label={t('refresh')} variant="outline" size={22}
          onclick={() => current.chat && load(current.chat, generation).catch((failure) => { error = errorText(failure); })} />
      {/if}
    </header>
    <div class="scroll" bind:this={log} role="log">
      {#if earlier}<p class="muted">{t('earlier')}</p>{/if}
      {#each current.messages as message (message.id)}
        <div class="message {message.role}">
          <Rich content={message.content} {proposals} {questions}
            onanswer={writable && !current.sending ? (answers) => send(answers) : undefined} />
          {#if message.role === 'assistant'}
            <span class="listen">
              <Btn icon={speaking === message.id ? 'stop' : 'volume'} label={speaking === message.id ? t('stop') : t('play')}
                onclick={() => (speaking === message.id ? stopVoice() : read(message))} />
            </span>
          {/if}
        </div>
      {/each}
      {#if current.sending}
        <div class="message assistant" aria-busy="true">
          <Rich content={conversation.visibleDraft(current.draft) || '…'} {proposals} {questions} />
        </div>
      {/if}
    </div>
    {#if writable}
      <div class="voice">
        <Btn icon="volume" label={t('readReplies')} variant={readReplies ? 'solid' : 'outline'} size={20} aria-pressed={readReplies}
          onclick={() => { readReplies = !readReplies; remember('readReplies', readReplies); }} />
        <Btn icon="listen" label={t('handsFree')} variant={handsFree ? 'solid' : 'outline'} size={20} aria-pressed={handsFree}
          onclick={() => { handsFree = !handsFree; remember('handsFree', handsFree); }} />
      </div>
      <form onsubmit={(event) => { event.preventDefault(); void send(); }}>
        <textarea bind:value={text} placeholder={t('placeholder')} aria-label={t('placeholder')} rows="2"></textarea>
        <Btn type="button" icon={listening ? 'stop' : 'mic'} label={listening ? t('stop') : t('dictate')} variant={listening ? 'solid' : 'outline'}
          size={22} aria-pressed={listening} disabled={current.sending} onclick={dictate} />
        {#if current.sending}
          <Btn type="button" icon="stop" label={t('stop')} variant="danger" size={22} disabled={!current.chat} onclick={stop} />
        {:else}
          <Btn type="submit" icon="send" label={t('send')} variant="solid" size={22} disabled={!text.trim()} />
        {/if}
      </form>
    {:else}
      <p class="muted">{t('readOnly')}</p>
    {/if}
  {/if}
  {#if error && screen !== 'scanning'}<p class="error" role="alert">{error}</p>{/if}
</main>

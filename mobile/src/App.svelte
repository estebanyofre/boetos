<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { onBackButtonPress } from '@tauri-apps/api/app';
  import { cancel as cancelScan, checkPermissions, Format, requestPermissions, scan } from '@tauri-apps/plugin-barcode-scanner';
  import { blocksAsText, blockStatuses, proposalStatuses } from '../../src/shared/questions';
  import Btn from '../../src/shared/Btn.svelte';
  import Icon from '../../src/shared/Icon.svelte';
  import Mascot from './Mascot.svelte';
  import { clearReminders, syncReminders } from './reminders.ts';
  import Rich from './Rich.svelte';
  import { look, restoreTheme, syncTheme } from './theme.svelte.ts';
  import * as conversation from './state.ts';
  import { APPROVALS, grouped, titleOf, type Approval, type Chat, type Message, type Overview, type Progress, type VoiceMode } from './state.ts';
  import { errorText, language, t } from './texts.ts';

  let screen = $state<'locked' | 'unpaired' | 'scanning' | 'pairing' | 'chats' | 'chat'>('locked');
  let error = $state('');
  let route = $state<'direct' | 'relay' | null>(null);
  /** Aviso corto de algo que cambió (por ejemplo, el modo de voz). */
  let notice = $state('');
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  let busy = $state(false);
  let code = $state('');
  let overview = $state<Overview>({ chats: [], projects: [], default_approval: 'semi_automatic' });
  let current = $state(conversation.open(null));
  /** Nivel y proyecto elegidos para un chat que todavía no existe en la PC. */
  let draft = $state<{ approval: Approval; project: string }>({ approval: 'semi_automatic', project: '' });
  let earlier = $state(false);
  let text = $state('');
  let log = $state<HTMLElement>();
  let field = $state<HTMLTextAreaElement>();
  let listening = $state(false);
  /** Id del mensaje que se está leyendo. */
  let speaking = $state<string | null>(null);
  let voice = $state<VoiceMode>(savedVoice());
  const proposals = $derived(proposalStatuses(current.messages));
  const questions = $derived(blockStatuses(current.messages));
  const groups = $derived(grouped(overview));
  /** El chat abierto en la lista de la PC; `undefined` si todavía no existe. */
  const saved = $derived(overview.chats.find((chat) => chat.id === current.chat));
  const level = $derived(saved?.approval ?? draft.approval);
  const project = $derived(saved?.project ?? draft.project);
  /** Cambia al bloquear o salir de un chat: lo que llegue tarde se ignora. */
  let generation = 0;
  let hiddenAt: number | null = null;

  function savedVoice(): VoiceMode {
    const saved = localStorage.getItem('voice') as VoiceMode | null;
    return saved && conversation.VOICE_MODES.includes(saved) ? saved : 'off';
  }

  /** Programa en el teléfono lo que la PC tenga pendiente; avisa solo si no podrá mostrarlo. */
  async function remind() {
    await syncReminders().catch((failure) => { error = errorText(failure); });
  }

  async function scrollDown() {
    await tick();
    log?.scrollTo(0, log.scrollHeight);
  }

  function announce(message: string) {
    clearTimeout(noticeTimer);
    notice = message;
    noticeTimer = setTimeout(() => { notice = ''; }, 2500);
  }

  /**
   * Muestra el fallo de un pedido a la PC. Si la PC ya no reconoce el teléfono no queda nada
   * que hacer en esta pantalla: se vuelve a la del QR. La llave guardada no se borra; la
   * reemplaza la vinculación nueva.
   */
  function fail(failure: unknown) {
    if (failure === 'unlinked') {
      generation++;
      void stopVoice();
      void clearReminders();
      overview = { chats: [], projects: [], default_approval: 'semi_automatic' };
      current = conversation.open(null);
      text = '';
      route = null;
      screen = 'unpaired';
    }
    error = errorText(failure);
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
    if (voice === 'free' && heard.trim()) await send();
  }

  /** Nada → lee las respuestas → manos libres → nada. */
  function cycleVoice() {
    const at = conversation.VOICE_MODES.indexOf(voice);
    voice = conversation.VOICE_MODES[(at + 1) % conversation.VOICE_MODES.length]!;
    localStorage.setItem('voice', voice);
    if (voice === 'off') void stopVoice();
    announce(t(`voice.${voice}`));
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
    overview = { chats: [], projects: [], default_approval: 'semi_automatic' };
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
      const list = await invoke<Overview>('chats');
      if (mine === generation) overview = list;
      void showRoute(mine);
      void syncTheme();
      void remind();
    } catch (failure) {
      if (mine === generation) fail(failure);
    }
  }

  /** Muestra por dónde va la conexión; vuelve a mirar porque suele pasar de relay a directa. */
  async function showRoute(mine: number) {
    for (const wait of [0, 4000, 8000]) {
      await new Promise((resolve) => setTimeout(resolve, wait));
      if (mine !== generation) return;
      route = await invoke<typeof route>('route').catch(() => null);
    }
  }

  async function load(chat: string, mine: number) {
    const [messages, more] = await invoke<[Message[], boolean]>('messages', { chat });
    if (mine !== generation) return;
    current = conversation.open(chat, messages);
    earlier = more;
    await scrollDown();
  }

  /** Abre un chat de la lista, o uno nuevo (sin proyecto, o del proyecto `of`). */
  async function openChat(chat: Chat | null, of = '') {
    const mine = ++generation;
    screen = 'chat';
    error = text = notice = '';
    earlier = false;
    draft = { approval: overview.default_approval, project: of };
    current = conversation.open(chat?.id ?? null);
    if (!chat) return;
    try {
      await load(chat.id, mine);
    } catch (failure) {
      if (mine === generation) fail(failure);
    }
  }

  /** Sigue un pedido largo (enviar o decidir) y deja el resultado en la pantalla. */
  async function carry(mine: number, request: (channel: Channel<Progress>) => Promise<Message>, onAccepted?: () => void) {
    const channel = new Channel<Progress>();
    channel.onmessage = (event) => {
      if (event.kind === 'accepted') onAccepted?.();
      if (mine !== generation) return;
      current = conversation.progress(current, event);
      void scrollDown();
    };
    const reply = await request(channel);
    // La respuesta pudo crear o cancelar un recordatorio, aunque ya se haya salido del chat.
    void remind();
    if (mine !== generation) return;
    current = conversation.done(current, reply);
    await scrollDown();
    if (voice !== 'off' && document.visibilityState === 'visible') {
      const finished = await read(reply);
      if (finished && voice === 'free' && mine === generation) void dictate();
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
    try {
      // Un chat nuevo nace con el primer mensaje, con el nivel y el proyecto elegidos.
      if (!current.chat) {
        const created = await invoke<Chat>('create_chat', { title: titleOf(content), approval: draft.approval, project: draft.project });
        if (mine !== generation) return;
        overview = { ...overview, chats: [created, ...overview.chats] };
        current = { ...current, chat: created.id };
      }
      const chat = current.chat!;
      await carry(mine, (channel) => invoke<Message>('send', { chat, text: content, progress: channel }), () => { accepted = true; });
    } catch (failure) {
      if (mine !== generation) return;
      current = conversation.failed(current);
      fail(failure);
      if (mine !== generation) return;
      // Lo que la PC no guardó vuelve al cuadro de texto; si lo guardó, pudo terminar la
      // respuesta aunque se haya cortado la conexión.
      if (!accepted && !answers) text = content;
      else if (current.chat) await load(current.chat, mine).catch(() => {});
    }
  }

  /** Decide una tarjeta desde el teléfono. */
  async function decide(card: string, decision: 'once' | 'reject') {
    const chat = current.chat;
    if (!chat || current.sending) return;
    const mine = generation;
    error = '';
    current = conversation.start(current);
    try {
      await carry(mine, (channel) => invoke<Message>('resolve', { chat, card, decision, progress: channel }));
    } catch (failure) {
      if (mine !== generation) return;
      current = conversation.failed(current);
      fail(failure);
      // La PC tiene el estado real de la tarjeta.
      await load(chat, mine).catch(() => {});
    }
  }

  async function stop() {
    if (current.chat) await invoke('cancel', { chat: current.chat }).catch(fail);
  }

  /** Cambia el nivel o el proyecto: en un chat nuevo se recuerda; en uno guardado, se cambia en la PC. */
  async function configure(change: { approval?: Approval; project?: string }) {
    if (!current.chat) {
      draft = { ...draft, ...change };
      return;
    }
    const chat = current.chat;
    error = '';
    try {
      const updated = await invoke<Chat>('configure_chat', {
        chat, approval: change.approval ?? null, project: change.project === undefined ? null : change.project,
      });
      overview = { ...overview, chats: overview.chats.map((item) => item.id === updated.id ? updated : item) };
    } catch (failure) {
      fail(failure);
    }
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
    await clearReminders();
    generation++;
    overview = { chats: [], projects: [], default_approval: 'semi_automatic' };
    screen = 'unpaired';
  }

  /** El cuadro de texto crece con lo escrito hasta cierto alto. */
  function grow() {
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = `${Math.min(field.scrollHeight, 132)}px`;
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
      return;
    }
    // El tema pudo cambiar en la PC mientras la app estaba atrás.
    if (screen === 'chats' || screen === 'chat') {
      void syncTheme();
      void remind();
    }
    if (screen === 'chat' && current.chat && !current.sending) {
      // Al volver solo importa enterarse de que la PC olvidó el teléfono; otro corte no se muestra.
      await load(current.chat, generation).catch((failure) => { if (failure === 'unlinked') fail(failure); });
    }
  }

  onMount(() => {
    document.documentElement.lang = language;
    restoreTheme();
    void unlock();
  });
</script>

<svelte:document onvisibilitychange={visibility} />

<main>
  {#if screen === 'locked'}
    <section class="center">
      <Mascot size={132} />
      <h1>Boetos</h1>
      <p>{t('locked')}</p>
      <Btn icon="shield" label={t('unlock')} variant="solid" size={34} disabled={busy} onclick={unlock} />
    </section>
  {:else if screen === 'unpaired'}
    <section class="center">
      <Mascot size={132} />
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
      <Mascot size={40} />
      <h1>{t('chats')}</h1>
      <Btn icon="refresh" label={t('refresh')} onclick={showChats} />
      <Btn icon="trash" label={t('forget')} variant="danger" onclick={forget} />
    </header>
    <div class="scroll with-fab">
      {#if route && !error}<p class="muted hint" role="status">{t(`route.${route}`)}</p>{/if}
      {#each groups as group (group.id || 'none')}
        <section class="group">
          {#if group.id}
            <div class="group-head">
              <Icon name="folder" size={14} />
              <h2>{group.name}</h2>
              <Btn icon="plus" label={t('newChatIn', group.name)} onclick={() => openChat(null, group.id)} />
            </div>
          {:else}
            <div class="group-head"><h2>{t('noProjectGroup')}</h2></div>
          {/if}
          {#each group.chats as chat (chat.id)}
            <button class="row" onclick={() => openChat(chat)}>
              <strong>{chat.title}</strong>
              <small><Icon name="shield" size={12} />{t(`level.${chat.approval}`)}</small>
            </button>
          {:else}
            {#if group.id}<p class="muted empty">{t('noChatsIn')}</p>{:else if overview.chats.length === 0 && !error}<p class="muted empty">{t('noChats')}</p>{/if}
          {/each}
        </section>
      {/each}
      {#if overview.projects.length === 0}<p class="muted hint">{t('noProjects')}</p>{/if}
    </div>
    <Btn class="fab" icon="plus" label={t('newChat')} variant="solid" size={26} onclick={() => openChat(null)} />
  {:else}
    <header>
      <Btn icon="back" label={t('back')} onclick={showChats} />
      <h1>{saved?.title ?? t('newChat')}</h1>
      <Btn icon={voice === 'free' ? 'listen' : 'volume'} label={t(`voice.${voice}`)} variant={voice === 'off' ? 'plain' : 'solid'}
        aria-pressed={voice !== 'off'} onclick={cycleVoice} />
      {#if current.chat && !current.sending}
        <Btn icon="refresh" label={t('refresh')} onclick={() => current.chat && load(current.chat, generation).catch(fail)} />
      {/if}
    </header>
    <div class="context">
      <label class={['chip', { on: project !== '' }]} title={t('project.help')}>
        <Icon name="folder" size={14} />
        <span class="sr-only">{t('project')}</span>
        <select aria-label={t('project')} bind:value={() => project, (value) => configure({ project: value })}>
          <option value="">{t('project.none')}</option>
          {#each overview.projects as item (item.id)}<option value={item.id}>{item.name}</option>{/each}
        </select>
      </label>
      <label class={['chip', { warning: level === 'automatic' }]} title={t(`level.${level}.help`)}>
        <Icon name="shield" size={14} />
        <span class="sr-only">{t('level')}</span>
        <select aria-label={t('level')} bind:value={() => level, (value) => configure({ approval: value as Approval })}>
          {#each APPROVALS as name (name)}<option value={name}>{t(`level.${name}`)}</option>{/each}
        </select>
      </label>
    </div>
    <div class="scroll" bind:this={log} role="log">
      {#if earlier}<p class="muted">{t('earlier')}</p>{/if}
      {#if current.messages.length === 0 && !current.sending}
        <div class="center">
          <Mascot size={132} />
          {#if look.greeting}<p>{look.greeting}</p>{/if}
        </div>
      {/if}
      {#each current.messages as message (message.id)}
        <div class="message {message.role}">
          <Rich content={message.content} {proposals} {questions}
            onanswer={!current.sending ? (answers) => send(answers) : undefined}
            ondecide={!current.sending ? decide : undefined} />
          {#if message.role === 'assistant'}
            <span class="listen">
              <Btn icon={speaking === message.id ? 'stop' : 'volume'} label={speaking === message.id ? t('stop') : t('play')}
                onclick={() => (speaking === message.id ? stopVoice() : read(message))} />
            </span>
          {/if}
        </div>
      {/each}
      {#if current.sending}
        <Mascot size={56} pose="thinking" />
        <div class="message assistant" aria-busy="true">
          <Rich content={conversation.visibleDraft(current.draft) || t('thinking')} {proposals} {questions} />
        </div>
      {/if}
    </div>
    {#if notice}<p class="notice" role="status">{notice}</p>{/if}
    <form class="composer" onsubmit={(event) => { event.preventDefault(); void send(); }}>
      <textarea bind:this={field} bind:value={text} rows="1" placeholder={t('placeholder')} aria-label={t('placeholder')}
        oninput={grow}></textarea>
      {#if current.sending}
        <Btn type="button" icon="stop" label={t('stop')} variant="solid" size={22} disabled={!current.chat} onclick={stop} />
      {:else if text.trim()}
        <Btn type="submit" icon="send" label={t('send')} variant="solid" size={22} />
      {:else}
        <Btn type="button" icon={listening ? 'stop' : 'mic'} label={listening ? t('stop') : t('dictate')} variant={listening ? 'solid' : 'plain'}
          size={22} aria-pressed={listening} onclick={dictate} />
      {/if}
    </form>
  {/if}
  {#if error && screen !== 'scanning'}<p class="error" role="alert">{error}</p>{/if}
</main>

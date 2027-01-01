<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { onBackButtonPress } from '@tauri-apps/api/app';
  import { cancel as cancelScan, checkPermissions, Format, requestPermissions, scan } from '@tauri-apps/plugin-barcode-scanner';
  import { blocksAsText, blockStatuses, proposalStatuses } from '../../src/shared/questions';
  import Btn from '../../src/shared/Btn.svelte';
  import Icon from '../../src/shared/Icon.svelte';
  import { prepareImage } from '../../src/shared/image';
  import Mascot from './Mascot.svelte';
  import { clearReminders, syncReminders } from './reminders.ts';
  import Places from './Places.svelte';
  import Rich from './Rich.svelte';
  import { look, restoreTheme, syncTheme } from './theme.svelte.ts';
  import * as conversation from './state.ts';
  import { APPROVALS, grouped, type Reminder, type Approval, type Chat, type ChatSession, type Message, type MessagePage, type Overview, type ParkedDrafts, type Progress, type Room, type VoiceMode } from './state.ts';
  import { errorText, language, t } from './texts.ts';

  let screen = $state<'locked' | 'unpaired' | 'scanning' | 'pairing' | 'chats' | 'chat'>('locked');
  let error = $state('');
  let route = $state<'direct' | 'relay' | null>(null);
  /** Aviso corto de algo que cambió (por ejemplo, el modo de voz). */
  let notice = $state('');
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  let busy = $state(false);
  let code = $state('');
  const emptyOverview: Overview = { chats: [], projects: [], default_approval: 'semi_automatic', next: null, responding: [] };
  let overview = $state<Overview>(emptyOverview);
  let listReading = $state(false);
  let reminders = $state<Reminder[]>([]);
  let listExtended = false;
  let foreground = $state(!document.hidden);
  let session = $state<ChatSession>({ rooms: {}, selected: null });
  let backgroundSendError = $state('');
  const room = $derived(session.selected);
  const empty = conversation.open(null);
  const current = $derived(room?.conversation ?? empty);
  const responding = $derived(current.sending || room?.responding === true);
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
  const level = $derived(saved?.approval ?? room?.config.approval ?? overview.default_approval);
  const project = $derived(saved?.project ?? room?.config.project ?? '');
  /** Cambia al bloquear o navegar: invalida efectos de pantalla, no los envíos. */
  let generation = 0;
  const background = conversation.backgroundLock(lock);
  let parked: ParkedDrafts | null = null;
  let locking: Promise<void> | null = null;

  function savedVoice(): VoiceMode {
    const saved = localStorage.getItem('voice') as VoiceMode | null;
    return saved && conversation.VOICE_MODES.includes(saved) ? saved : 'off';
  }

  /** Lista lo de la PC y programa en el teléfono lo pendiente; avisa solo si no podrá mostrarlo. */
  async function remind() {
    const mine = generation;
    await syncReminders((items) => { if (mine === generation) reminders = items; })
      .catch((failure) => { error = errorText(failure); });
  }

  /** Cancela un pendiente (con confirmación) o descarta un perdido, y vuelve a leer la lista. */
  async function removeReminder(item: Reminder) {
    if (!item.lost && !window.confirm(t('reminder.cancelAsk', item.text))) return;
    try {
      await invoke('remove_reminder', { id: item.id });
    } catch (failure) {
      // Si ya no está, alcanza con releer.
      if (failure !== 'not_found') {
        fail(failure);
        return;
      }
    }
    await remind();
  }

  const when = (seconds: number) =>
    new Date(seconds * 1000).toLocaleString(language, { dateStyle: 'medium', timeStyle: 'short' });

  async function scrollDown() {
    await tick();
    log?.scrollTo(0, log.scrollHeight);
  }

  function announce(message: string) {
    clearTimeout(noticeTimer);
    notice = message;
    noticeTimer = setTimeout(() => { notice = ''; }, 2500);
  }

  /** Descarta el chat seleccionado, los borradores y los avisos de la vinculación anterior. */
  function clearSession() {
    session.expired = true;
    session = { rooms: {}, selected: null };
    parked = null;
    backgroundSendError = '';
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
      void invoke('places_clear').catch(() => {});
      reminders = [];
      overview = emptyOverview;
      clearSession();
      route = null;
      screen = 'unpaired';
    }
    error = errorText(failure);
  }

  /** Lee un mensaje; devuelve si llegó al final sin que lo cortaran. */
  async function read(message: Message): Promise<boolean> {
    if (!conversation.canRead(message)) return false;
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
    const target = room;
    if (!target || screen !== 'chat' || target.waitingForText) return;
    if (listening) {
      await invoke('stop_listening').catch(() => {});
      return;
    }
    const mine = generation;
    const before = target.text;
    listening = true;
    error = '';
    await invoke('stop_speaking').catch(() => {});
    if (mine !== generation) {
      listening = false;
      return;
    }
    const partial = new Channel<{ text: string }>();
    partial.onmessage = (heard) => {
      if (listening && mine === generation && !target.waitingForText) target.text = conversation.dictated(before, heard.text);
    };
    let heard = '';
    try {
      heard = await invoke<string>('listen', { language: navigator.language, partial });
    } catch (failure) {
      if (mine === generation) error = errorText(failure);
    }
    listening = false;
    if (mine !== generation || target.waitingForText || target.conversation.sending) return;
    target.text = conversation.dictated(before, heard);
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

  /** Autentica y restaura el último chat de esta sesión, si había uno abierto. */
  async function unlock() {
    if (busy || document.hidden) return;
    busy = true;
    error = '';
    try {
      if (locking) {
        await locking.catch(() => invoke<void>('lock'));
        locking = null;
      }
      if (document.hidden) return;
      const paired = await invoke<boolean>('unlock', { title: t('unlock') });
      if (paired && parked) {
        const { rooms, selectedKey } = parked;
        session = { rooms, selected: null };
        session.selected = selectedKey === null ? null : session.rooms[selectedKey] ?? null;
        parked = null;
      }
      if (paired && room) {
        const target = room;
        const mine = ++generation;
        screen = 'chat';
        if (document.hidden) background.hide();
        await Promise.all([refreshChats(mine), reload(target, mine)]);
      } else if (paired) await showChats();
      else {
        clearSession();
        screen = 'unpaired';
      }
    } catch (failure) {
      error = errorText(failure);
    } finally {
      busy = false;
    }
  }

  /** Al vencer el plazo, retira la sesión de la vista y cierra la conexión; reserva los borradores. */
  function lock() {
    if (screen !== 'chat' && screen !== 'chats') return;
    generation++;
    void stopVoice();
    screen = 'locked';
    parked = conversation.parkDrafts(session);
    session = { rooms: {}, selected: null };
    overview = emptyOverview;
    reminders = [];
    listReading = listExtended = false;
    route = null;
    backgroundSendError = '';
    notice = code = error = '';
    locking = invoke<void>('lock');
    void locking.catch((failure) => { error = errorText(failure); });
  }

  /** Vuelve a la lista sin cancelar un envío ya pedido. */
  async function showChats() {
    const mine = ++generation;
    void stopVoice();
    screen = 'chats';
    if (document.hidden) background.hide();
    session.selected = null;
    listReading = listExtended = false;
    error = '';
    await refreshChats(mine);
  }

  /** Actualiza lista, tema y recordatorios de la vista autenticada `mine`. */
  async function refreshChats(mine: number) {
    await readChats(mine, 'initial');
    if (mine !== generation) return;
    void showRoute(mine);
    void syncTheme();
    void remind();
  }

  /** Carga otra página o refresca la primera; conserva las páginas pedidas al sondear. */
  async function readChats(mine: number, mode: 'initial' | 'older' | 'poll') {
    const after = mode === 'older' ? overview.next : null;
    if (listReading || (mode === 'older' && !after)) return;
    listReading = true;
    const before = overview.chats;
    try {
      const list = await invoke<Overview>('chats', { after });
      if (mine !== generation) return;
      const older = mode === 'older';
      // Una creación iniciada antes de volver puede completarse mientras llega la página.
      const previous = listExtended || older ? overview.chats : overview.chats.filter((chat) =>
        !before.some((item) => item.id === chat.id));
      overview = {
        ...list,
        chats: conversation.mergeChatPage(previous, list.chats, !older),
        next: listExtended && !older ? overview.next : list.next,
      };
      if (older) listExtended = true;
    } catch (failure) {
      if (mine === generation && (mode !== 'poll' || failure === 'unlinked')) fail(failure);
    } finally {
      if (mine === generation) listReading = false;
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

  /** Lee la parte pedida del historial; conserva el ancla al anteponer mensajes anteriores. */
  async function load(target: Room, mine: number, direction: 'latest' | 'earlier' | 'newer' = 'latest') {
    const previous = target.conversation;
    const chat = previous.chat;
    if (!chat || previous.sending || target.reading) return;
    target.reading = true;
    try {
      const before = direction === 'earlier' ? previous.messages[0]?.ordinal ?? null : null;
      const after = direction === 'newer' ? previous.messages.at(-1)?.ordinal ?? 0 : null;
      const page = await invoke<MessagePage>('messages', { chat, before, after });
      if (mine !== generation || target.conversation !== previous) return;
      const view = log;
      const top = view?.scrollTop ?? 0;
      const height = view?.scrollHeight ?? 0;
      const atEnd = !view || height - top - view.clientHeight < 40;
      conversation.applyMessagePage(target, page, direction);
      if (direction === 'latest' || (direction === 'newer' && page.messages.length && atEnd)) {
        await scrollDown();
      } else if (direction === 'earlier' && view) {
        await tick();
        if (mine === generation && view === log) view.scrollTop = top + view.scrollHeight - height;
      }
    } finally {
      target.reading = false;
    }
  }

  /** Recarga el chat y muestra el error solo si sigue activa la vista que lo pidió. */
  async function reload(target: Room, mine: number) {
    await load(target, mine).catch((failure) => { if (mine === generation) fail(failure); });
  }

  /** Abre un chat de la lista, o uno nuevo (sin proyecto, o del proyecto `of`). */
  async function openChat(chat: Chat | null, of = '') {
    const mine = ++generation;
    screen = 'chat';
    error = notice = '';
    backgroundSendError = '';
    listReading = false;
    const target = conversation.selectRoom(session, chat, overview.default_approval, of);
    if (chat) target.responding = overview.responding.includes(chat.id);
    await reload(target, mine);
  }

  /** Navigates to an available origin using the existing chat-opening protocol. */
  function openMemorySource(id: string) {
    const source = overview.chats.find((chat) => chat.id === id);
    if (source) void openChat(source);
    else notice = t('chatMemory.sourceUnavailable');
  }

  /** Sondea solo la vista abierta y solo en primer plano, sin acumular pedidos simultáneos. */
  async function poll() {
    if (document.hidden) return;
    const mine = generation;
    if (screen === 'chats') await readChats(mine, 'poll');
    else if (screen === 'chat' && room) {
      await load(room, mine, room.loaded ? 'newer' : 'latest').catch((failure) => {
        if (mine === generation && failure === 'unlinked') fail(failure);
      });
    }
  }

  $effect(() => {
    if (!foreground || (screen !== 'chats' && screen !== 'chat')) return;
    const timer = setInterval(() => void poll(), 3000);
    return () => clearInterval(timer);
  });

  /** Presenta la respuesta de este chat y aplica el modo de voz si sigue abierto y visible. */
  async function showReply(target: Room, reply: Message) {
    if (screen === 'chat' || screen === 'chats') void remind();
    if (screen !== 'chat' || target !== room) return;
    const mine = generation;
    await scrollDown();
    if (mine === generation && conversation.canRead(reply) && voice !== 'off' && document.visibilityState === 'visible') {
      const finished = await read(reply);
      if (finished && voice === 'free' && mine === generation) void dictate();
    }
  }

  let picker: HTMLInputElement | undefined = $state();
  let camera: HTMLInputElement | undefined = $state();

  /** Suma fotos al borrador: hasta 4, achicadas para que entren en un envío. */
  async function attach(files: File[]) {
    const target = room;
    if (!target) return;
    error = '';
    for (const file of files) {
      if (target.images.length >= 4) { error = t('imagesMax'); break; }
      const ready = await prepareImage(file, 1600, 700_000).catch(() => undefined);
      if (!ready) error = t('imageFailed');
      else if (target.images.length < 4) target.images.push(ready.url);
    }
  }

  /** Envía el borrador de este chat o `answers`; navegar solo cambia dónde se muestra el resultado. */
  async function send(answers?: string) {
    const target = room;
    if (!target || responding) return;
    const owner = session;
    error = '';
    try {
      const reply = await conversation.sendMessage(owner, target, {
        create: (config) => invoke<Chat>('create_chat', { ...config }),
        created: (created) => {
          target.config = { approval: created.approval, project: created.project };
          if (owner === session && (screen === 'chat' || screen === 'chats')) {
            overview = { ...overview, chats: [created, ...overview.chats.filter((item) => item.id !== created.id)] };
          }
        },
        untitled: t('imagesAttached'),
        send: (chat, text, requestId, update, images) => {
          if (owner !== session) return Promise.reject('auth');
          const channel = new Channel<Progress>();
          channel.onmessage = update;
          return invoke<Message>('send', { chat, text, requestId, images, progress: channel });
        },
        updated: () => { if (screen === 'chat' && target === room) void scrollDown(); },
      }, answers);
      if (!reply || owner !== session) return;
      if (reply.role === 'user' && screen === 'chat' && target === room) await reload(target, generation);
      await showReply(target, reply);
    } catch (failure) {
      if (owner !== session) return;
      if (failure === 'busy') target.responding = true;
      if (failure === 'unlinked' && screen !== 'locked') fail(failure);
      else if (screen === 'chat' && target === room) await load(target, generation).catch(() => {});
      else if (target !== room) backgroundSendError = t('sendFailedElsewhere', errorText(failure));
    }
  }

  /** Decide una tarjeta del chat abierto y mantiene su progreso aunque se vuelva a la lista. */
  async function decide(card: string, decision: 'once' | 'reject') {
    const target = room;
    const chat = current.chat;
    if (!target || !chat || responding) return;
    const owner = session;
    error = '';
    target.conversation = conversation.start(current);
    const channel = new Channel<Progress>();
    channel.onmessage = (event) => {
      if (owner !== session) return;
      target.conversation = conversation.progress(target.conversation, event);
      if (screen === 'chat' && target === room) void scrollDown();
    };
    try {
      const reply = await invoke<Message>('resolve', { chat, card, decision, progress: channel });
      if (owner !== session) return;
      target.conversation = conversation.done(target.conversation, reply);
      await showReply(target, reply);
    } catch (failure) {
      if (owner !== session) return;
      target.conversation = conversation.failed(target.conversation);
      if (screen !== 'chat' || target !== room) return;
      fail(failure);
      // La PC tiene el estado real de la tarjeta.
      if (target === room) await load(target, generation).catch(() => {});
    }
  }

  type Goal = { text: string; state: 'active' | 'paused' | 'met' | 'stopped' | 'cancelled'; turns: number; max_turns: number; note: string };
  let goal = $state<{ chat: string; value: Goal } | null>(null);

  /** Consulta o controla el objetivo del chat abierto. Una PC anterior no lo conoce: se ignora. */
  async function readGoal(action: 'start' | 'pause' | 'cancel' | null = null) {
    const chat = current.chat;
    if (!chat) return;
    try {
      const value = await invoke<Goal | null>('goal', { chat, action });
      goal = value ? { chat, value } : null;
    } catch (failure) {
      if (action) fail(failure);
    }
  }

  $effect(() => {
    if (!foreground || screen !== 'chat' || !current.chat) return;
    void readGoal();
    const timer = setInterval(() => void readGoal(), 5000);
    return () => clearInterval(timer);
  });

  async function stop() {
    if (current.chat) await invoke('cancel', { chat: current.chat }).catch(fail);
  }

  /** Cambia el nivel o el proyecto: en un chat nuevo se recuerda; en uno guardado, se cambia en la PC. */
  async function configure(change: { approval?: Approval; project?: string }) {
    const target = room;
    if (!target) return;
    if (!current.chat) {
      if (!current.sending) target.config = { ...target.config, ...change };
      return;
    }
    const chat = current.chat;
    const owner = session;
    const mine = generation;
    error = '';
    try {
      const updated = await invoke<Chat>('configure_chat', {
        chat, approval: change.approval ?? null, project: change.project === undefined ? null : change.project,
      });
      if (owner !== session) return;
      target.config = { approval: updated.approval, project: updated.project };
      overview = { ...overview, chats: overview.chats.map((item) => item.id === updated.id ? updated : item) };
    } catch (failure) {
      if (mine === generation) fail(failure);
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

  /** Desvincula el teléfono y descarta todos los borradores de esta PC. Propaga errores del IPC. */
  async function forget() {
    if (!window.confirm(t('forgetAsk'))) return;
    await invoke('forget');
    await clearReminders();
    await invoke('places_clear').catch(() => {});
    generation++;
    reminders = [];
    overview = emptyOverview;
    clearSession();
    screen = 'unpaired';
  }

  $effect(() => {
    document.documentElement.classList.toggle('scanning', screen === 'scanning');
  });

  $effect(() => {
    // Ajusta el alto también al restaurar un borrador, no solo cuando se escribe.
    room?.text;
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = `${Math.min(field.scrollHeight, 132)}px`;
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

  /** Arma el bloqueo al ocultar; al volver, autentica si venció o sincroniza la vista abierta. */
  async function visibility() {
    foreground = !document.hidden;
    if (document.hidden) {
      if (screen === 'chat' || screen === 'chats') background.hide();
      void stopVoice();
      return;
    }
    background.show();
    if (screen === 'locked') {
      await unlock();
      return;
    }
    // El tema pudo cambiar en la PC mientras la app estaba atrás.
    if (screen === 'chats' || screen === 'chat') {
      void syncTheme();
      void remind();
    }
    await poll();
  }

  onMount(() => {
    document.documentElement.lang = language;
    restoreTheme();
    void unlock();
    return background.cancel;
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
              <small><Icon name="shield" size={12} />{t(`level.${chat.approval}`)}
                {#if overview.responding.includes(chat.id)} · {t('responding')}{/if}</small>
            </button>
          {:else}
            {#if group.id && !overview.next}<p class="muted empty">{t('noChatsIn')}</p>{:else if overview.chats.length === 0 && !error}<p class="muted empty">{t('noChats')}</p>{/if}
          {/each}
        </section>
      {/each}
      {#if overview.next}
        <button type="button" class="row" disabled={listReading} onclick={() => readChats(generation, 'older')}>
          {t('moreChats')}
        </button>
      {/if}
      {#if overview.projects.length === 0}<p class="muted hint">{t('noProjects')}</p>{/if}
      {#if reminders.length}
        <section class="group" aria-labelledby="reminders-title">
          <div class="group-head"><h2 id="reminders-title">{t('reminders')}</h2></div>
          <ul class="reminders">
            {#each reminders as item (item.id)}
              <li class="row">
                <span><strong>{item.text}</strong>
                  <small><time datetime={new Date(item.at * 1000).toISOString()}>{when(item.at)}</time>{#if item.lost} · {t('reminder.lost')}{/if}</small></span>
                <Btn icon={item.lost ? 'close' : 'trash'} variant="danger"
                  label={t(item.lost ? 'reminder.discard' : 'reminder.cancel', item.text)} onclick={() => removeReminder(item)} />
              </li>
            {/each}
          </ul>
        </section>
      {/if}
      <Places />
    </div>
    <Btn class="fab" icon="plus" label={t('newChat')} variant="solid" size={26} onclick={() => openChat(null)} />
  {:else if room}
    <header>
      <Btn icon="back" label={t('back')} onclick={showChats} />
      <h1>{saved?.title ?? room.title ?? t('newChat')}</h1>
      <Btn icon={voice === 'free' ? 'listen' : 'volume'} label={t(`voice.${voice}`)} variant={voice === 'off' ? 'plain' : 'solid'}
        aria-pressed={voice !== 'off'} onclick={cycleVoice} />
      {#if current.chat && !current.sending}
        <Btn icon="refresh" label={t('refresh')} onclick={() => room && reload(room, generation)} />
      {/if}
    </header>
    <div class="context">
      <label class={['chip', { on: project !== '' }]} title={t('project.help')}>
        <Icon name="folder" size={14} />
        <span class="sr-only">{t('project')}</span>
        <select aria-label={t('project')} disabled={!current.chat && current.sending} bind:value={() => project, (value) => configure({ project: value })}>
          <option value="">{t('project.none')}</option>
          {#each overview.projects as item (item.id)}<option value={item.id}>{item.name}</option>{/each}
        </select>
      </label>
      <label class={['chip', { warning: level === 'automatic' }]} title={t(`level.${level}.help`)}>
        <Icon name="shield" size={14} />
        <span class="sr-only">{t('level')}</span>
        <select aria-label={t('level')} disabled={!current.chat && current.sending} bind:value={() => level, (value) => configure({ approval: value as Approval })}>
          {#each APPROVALS as name (name)}<option value={name}>{t(`level.${name}`)}</option>{/each}
        </select>
      </label>
    </div>
    {#if goal && goal.chat === current.chat && goal.value.state !== 'cancelled'}
      <div class="goal">
        <p><strong>{t('goal')}: {t(`goal.${goal.value.state}`)}</strong> · {goal.value.turns}/{goal.value.max_turns} · {goal.value.text}</p>
        {#if goal.value.note}<p class="notice">{goal.value.note}</p>{/if}
        <div>
          {#if goal.value.state === 'active'}
            <button type="button" class="row" onclick={() => readGoal('pause')}>{t('goal.pause')}</button>
          {:else if goal.value.state !== 'met'}
            <button type="button" class="row" onclick={() => readGoal('start')}>{t('goal.resume')}</button>
          {/if}
          <button type="button" class="row" onclick={() => readGoal('cancel')}>{t('goal.cancel')}</button>
        </div>
      </div>
    {/if}
    <div class="scroll" bind:this={log} role="log">
      {#if room.earlier}
        <button type="button" class="row" disabled={room.reading || current.sending}
          onclick={() => room && load(room, generation, 'earlier').catch(fail)}>{t('earlier')}</button>
      {/if}
      {#if current.messages.length === 0 && !responding}
        <div class="center">
          <Mascot size={132} />
          {#if look.greeting}<p>{look.greeting}</p>{/if}
        </div>
      {/if}
      {#each current.messages as message (message.id)}
        {const incomplete = $derived(message.status === 'stopped' || message.status === 'failed')}
        <div class="message {message.role}">
          {#if incomplete}
            <p class="notice">{t(message.status === 'stopped' ? 'reply.stopped' : 'reply.failed')}
              {#if message.error_code} · {errorText(message.error_code)}{/if}
            </p>
          {/if}
          <Rich content={message.content} {proposals} {questions} showSources={message.role === 'assistant'}
            onmemory={openMemorySource}
            onpropose={(message) => { if (room) { room.text = message; field?.focus(); } }}
            onanswer={!responding && !incomplete ? (answers) => send(answers) : undefined}
            ondecide={!responding ? decide : undefined} />
          {#if conversation.canRead(message)}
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
          <Rich content={conversation.visibleDraft(current.draft) || t('thinking')} {proposals} {questions} showSources onmemory={openMemorySource} />
        </div>
      {/if}
    </div>
    {#if room.responding && !current.sending}<p class="notice" role="status">{t('responding')}</p>{/if}
    {#if notice}<p class="notice" role="status">{notice}</p>{/if}
    {#if room.images.length}
      <ul class="attached" aria-label={t('imagesAttached')}>
        {#each room.images as url, index (index)}
          <li><img src={url} alt="{t('image')} {index + 1}" />
            <Btn type="button" icon="close" label="{t('removeImage')} {index + 1}" size={16} onclick={() => room?.images.splice(index, 1)} /></li>
        {/each}
      </ul>
    {/if}
    <form class="composer" onsubmit={(event) => { event.preventDefault(); void send(); }}>
      <textarea bind:this={field} bind:value={room.text} name="message" rows="1" readonly={room.waitingForText}
        placeholder={t('placeholder')} aria-label={t('placeholder')}></textarea>
      <input type="file" accept="image/*" multiple hidden bind:this={picker}
        onchange={(event) => { void attach([...(event.currentTarget.files ?? [])]); event.currentTarget.value = ''; }} />
      <Btn type="button" icon="image" label={t('attachImage')} size={22} onclick={() => picker?.click()} />
      <!-- `capture` abre la cámara: el permiso lo pide Android recién al tocar. -->
      <input type="file" accept="image/*" capture="environment" hidden bind:this={camera}
        onchange={(event) => { void attach([...(event.currentTarget.files ?? [])]); event.currentTarget.value = ''; }} />
      <Btn type="button" icon="camera" label={t('takePhoto')} size={22} onclick={() => camera?.click()} />
      {#if responding}
        <Btn type="button" icon="stop" label={t('stop')} variant="solid" size={22} disabled={!current.chat} onclick={stop} />
      {:else if room.text.trim() || room.images.length}
        <Btn type="submit" icon="send" label={t('send')} variant="solid" size={22} />
      {:else}
        <Btn type="button" icon={listening ? 'stop' : 'mic'} label={listening ? t('stop') : t('dictate')} variant={listening ? 'solid' : 'plain'}
          size={22} aria-pressed={listening} onclick={dictate} />
      {/if}
    </form>
  {/if}
  {#if error && screen !== 'scanning'}
    <p class="error" role="alert">{error}</p>
  {:else if screen === 'chat' && room?.sendError}
    <p class="error" role="alert">{errorText(room.sendError)}</p>
  {:else if backgroundSendError && (screen === 'chat' || screen === 'chats')}
    <p class="error" role="alert">{backgroundSendError}</p>
  {/if}
</main>

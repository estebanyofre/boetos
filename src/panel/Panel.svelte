<script lang="ts">
  import ChatGptStrip from './ChatGptStrip.svelte';
  import WorkflowPauses from './WorkflowPauses.svelte';
  import { onMount, tick, untrack } from 'svelte';
  import Btn from '../shared/Btn.svelte';
  import Icon from '../shared/Icon.svelte';
  import RichContent from './RichContent.svelte';
  import Markdown from '../shared/Markdown.svelte';
  import CopyButton from '../shared/CopyButton.svelte';
  import ConversationHistory from './ConversationHistory.svelte';
  import ChatMemoryDialog from './ChatMemoryDialog.svelte';
  import GoalDialog from './GoalDialog.svelte';
  import { conversationMessageMarkdown } from './conversation-markdown';
  import AnswerCard from './AnswerCard.svelte';
  import AttachmentStrip from './AttachmentStrip.svelte';
  import { Attachments } from './attachments.svelte';
  import CaptureDialog from './CaptureDialog.svelte';
  import { captureScreen } from './screen-capture';
  import MessageImages from './MessageImages.svelte';
  import ApprovalSelect from './ApprovalSelect.svelte';
  import ProjectSelect from './ProjectSelect.svelte';
  import ResolutionCard from './ResolutionCard.svelte';
  import type { ProposalBlock, ProposalButton, ProposalStatus } from '../shared/proposals';
  import { invoke } from '@tauri-apps/api/core';
  import { answersMessage, answersOf, blockStatuses, proposalsOf, proposalStatuses, resolutionOf, splitBlocks, splitImages, type AnswerBlock } from '../shared/questions';
  import AppMark from '../shared/AppMark.svelte';
  import Character from '../shared/avatar/Character.svelte';
  import { animationFor } from '../shared/avatar/catalog';
  import { lookup, setLanguage, t } from '../shared/i18n.svelte';
  import { REMOTE_CHANGED_EVENT, type AppSettingsView, type Message } from '../shared/ipc.generated';
  import { watchLanguage } from '../shared/language';
  import { duration, ease } from '../shared/motion';
  import { playChime } from './chime';
  import { listen } from '@tauri-apps/api/event';
  import { chatPhaseOf, hidePanel, idle, native, publishDemoFragment, setChatPhase, setListening, signalWake, watchReducedMotion, watchShell, watchStopListening } from '../shared/visual-host';
  import { nativeConversationApi, type ConversationApi } from './conversation-api';
  import { ConversationSync, PAGE, STEP } from './conversations.svelte';
  import Activity from './Activity.svelte';
  import { orchestra, startOrchestra } from './orchestra.svelte';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import { loadShortcuts, unregistered } from './shortcuts.svelte';
  import { confirmAction } from './confirm.svelte';
  import ResizeGrips from './ResizeGrips.svelte';
  import ReviewPane from './ReviewPane.svelte';
  import { nativeReviewApi, type ReviewApi } from './review-api';
  import { nativeTaskApi, type TaskApi } from './task-api';
  import { TaskSync } from './task-sync.svelte';
  import { Listener, ackPhrase, listenPrefs, usingHeadphones, type ListenHooks } from './listen.svelte';
  import { VoiceController } from './voice.svelte';
  import { restorePanelSize, watchPanelSize } from './window-size';
  import { syncUiFromHost, watchAgent } from './ui-apply';

  type View = 'chat' | 'settings' | 'activity';
  type SettingsTab = 'system' | 'voice' | 'memory' | 'provider' | 'agents' | 'projects' | 'triggers' | 'skills' | 'mcp' | 'avatar' | 'review' | 'profiles';

  let currentView = $state<View>('chat');
  let settingsTab = $state<SettingsTab>();
  let settingsModule = $state<Promise<typeof import('./Settings.svelte')>>();
  /** Ajustes se monta al visitarlo y se conserva oculto: el diff a medio pegar no se pierde al volver al chat. */
  let settingsVisited = $state(false);
  let viewport: HTMLElement | undefined = $state();
  let scroller: HTMLElement | undefined = $state();
  let navigation = 0;
  let visible = $state(!native);
  let reduced = $state(false);
  let hostError = $state('');
  let sync = $state<TaskSync>();
  let review = $state<ReviewApi>();
  let settings = $state<AppSettingsView>();
  let conversations = $state<ConversationSync>();
  const repeatable = $derived(conversations?.repeatable);
  /** Lo escrito y sin enviar en el chat elegido. */
  let chat = $state('');
  /** De qué chat es `chat` (`''`: uno nuevo; sin definir hasta leer la lista) y lo escrito en los demás. */
  let chatOf: string | undefined;
  const unsent = new Map<string, string>();
  let chatField: HTMLTextAreaElement | undefined = $state();
  const attachments = new Attachments();
  let picker: HTMLInputElement | undefined = $state();
  /** Las imágenes son del chat donde se adjuntaron. */
  let attachedIn: string | undefined;
  $effect(() => {
    const selected = conversations?.selected;
    untrack(() => {
      if (attachedIn && attachedIn !== selected) attachments.clear();
      attachedIn = selected;
    });
  });

  /** La captura recién tomada, hasta que se adjunta o se descarta. */
  let captured = $state('');
  let capturing = false;

  async function lookAtScreen() {
    if (capturing) return;
    capturing = true;
    attachments.error = '';
    try { captured = (await captureScreen()) ?? ''; }
    catch { attachments.error = 'capture'; }
    finally { capturing = false; }
  }

  /** Pegar o soltar imágenes las adjunta; el texto sigue su camino. */
  function attachFrom(event: Event, data: DataTransfer | null) {
    const files = [...(data?.files ?? [])].filter((file) => file.type.startsWith('image/'));
    if (!native || !files.length) return;
    event.preventDefault();
    void attachments.add(files);
  }
  let historyOpen = $state(false);
  let historyButton: HTMLButtonElement | undefined = $state();
  const voice = new VoiceController();
  /** Lo que se anuncia al lector de pantalla: que está respondiendo y, una vez, la respuesta completa. */
  let announced = $state('');

  /**
   * Dice en voz alta la respuesta recién terminada si la persona lo activó o si conversa con la
   * escucha activa y el panel oculto: ahí la voz es la única forma de enterarse, también de un fallo.
   */
  $effect(() => {
    const done = conversations?.finished;
    if (!done) return;
    untrack(() => {
      // Una respuesta de otro chat espera a que se lo abra: no se lee encima de este.
      if (!conversations || done.conversationId !== conversations.selected) return;
      const { message, error } = done;
      const partial = message?.status === 'stopped' || message?.status === 'failed';
      announced = partial ? [t(message.status === 'stopped' ? 'conv.stopped' : 'conv.failed'), message.status === 'failed' && error && syncError(error)].filter(Boolean).join('. ')
        : message ? splitBlocks(message.content).filter((part) => typeof part === 'string').join(' ') : '';
      const unseen = !visible && listener.handsFree;
      if (!unseen && !voice.view?.config.speak_replies) return;
      if (message && !partial) {
        const pending = unseen && proposalsOf(message.content).length > 0;
        // Lo que ya se fue leyendo mientras llegaba no se repite.
        void voice.follow(liveSpeech(done.conversationId), pending ? `${message.content}\n\n${t('voice.needsPanel')}` : message.content, true, message.id);
      } else if (unseen && error && error !== 'cancelled') {
        void voice.speak(t('voice.replyFailed', { reason: syncError(error) }));
      }
    });
  });

  /** Cuántas respuestas terminaron: cada una que llega se lee con su propia clave. */
  let replies = 0;
  const liveSpeech = (conversationId: string) => `live:${conversationId}:${replies}`;

  /** Con lectura en voz alta, empieza con la primera frase sin esperar la respuesta completa. */
  $effect(() => {
    const id = conversations?.selected;
    const draft = id && conversations?.replying ? conversations.draft : '';
    if (!id || !draft) return;
    untrack(() => {
      if (voice.view?.config.speak_replies || (!visible && listener.handsFree)) void voice.follow(liveSpeech(id), draft, false);
    });
  });
  $effect(() => {
    if (conversations?.replying) return;
    cutting = false;
    // Al empezar la siguiente, la clave cambia.
    return () => { replies++; };
  });

  /** Confirma el aviso de efectos antes de repetir la última respuesta del chat. */
  async function repeatReply(previous: Message): Promise<void> {
    const sync = conversations;
    if (!sync || !await sync.repeat(previous) || sync.selected !== previous.conversation_id) return;
    const label = t(previous.role === 'assistant' && previous.status === 'complete' ? 'conv.regenerate' : 'conv.retry');
    if (await confirmAction(t('conv.repeatNotice'), label)) await sync.repeat(previous, true);
  }

  /** Identificador de la confirmación hablada de la escucha activa. */
  const ACK_ID = 'listen-ack';
  /** Margen tras terminar de hablar en el que aún puede quedar eco o audio en cola. */
  const ECHO_TAIL_MS = 900;
  let spokeAt = 0;
  /** Si la salida es un auricular (se mira al abrir el micrófono). */
  let headphones = false;
  /** Se cortó la respuesta hablando: hasta que termine de cancelarse no cuenta como «ocupada». */
  let cutting = false;
  /** Lo último que se alcanzó a oír cuando la interrumpieron; viaja con el mensaje siguiente. */
  let interruptedAt = '';
  const listener = new Listener();
  /** Lo que había escrito en el campo cuando empezó el mensaje dictado; lo dictado se agrega detrás. */
  let dictationBase = '';
  /** El mensaje se dicta con el panel oculto: va aparte, sin tocar el borrador del campo. */
  let detached = false;

  /** Conecta la escucha con el campo de texto y el envío del chat. */
  const hooks: ListenHooks = {
    echo: () => (listenPrefs.ack && voice.view ? ackPhrase(voice.view.config.language) : undefined),
    wake() {
      playChime();
      if (native) signalWake();
      // «Te estoy escuchando» en el idioma de la voz, salvo que se haya apagado.
      if (listenPrefs.ack && voice.view) {
        spokeAt = Date.now();
        void voice.speak(ackPhrase(voice.view.config.language), ACK_ID);
      }
    },
    begin() {
      detached = !visible;
      dictationBase = detached ? '' : chat.trim();
    },
    text(value) { if (!detached) chat = [dictationBase, value].filter(Boolean).join(' '); },
    send(value) {
      if (interruptedAt) value = `${t('voice.interrupted', { heard: interruptedAt })} ${value}`;
      interruptedAt = '';
      if (detached) return void sendSpoken(value);
      chat = [dictationBase, value].filter(Boolean).join(' ');
      dictationBase = '';
      void sendMessage();
    },
    error(code, { stopped, lost, partial }) {
      // Con el panel visible, `text` ya lo dejó en el campo.
      if (detached && partial) chat = [chat.trim(), partial].filter(Boolean).join(' ');
      const unseen = !visible;
      const reason = lookup(`voice.err.${code}`, undefined, t('voice.err.unknown'));
      const notice = [stopped && t('voice.stopped', { reason }), lost && t(partial ? 'voice.partial' : 'voice.lost')]
        .filter(Boolean).join(' ');
      if (unseen && notice) void voice.speak(notice);
      voice.error = code;
    },
    recovered() { voice.error = ''; },
    // Mientras la app habla (también la confirmación «te estoy escuchando») y un instante después, el
    // micrófono podría captarla: no se escucha, para que no se dicte lo que dice la propia app.
    busy: () => {
      if (voice.speaking) spokeAt = Date.now();
      return voice.speaking || Date.now() - spokeAt < ECHO_TAIL_MS || ((conversations?.replying ?? false) && !cutting);
    },
    interruptible: () => voice.speaking && voice.speakingId !== ACK_ID
      && (listenPrefs.interrupt === 'on' || (listenPrefs.interrupt === 'auto' && headphones)),
    interrupt() {
      interruptedAt = voice.heard();
      voice.stopSpeaking();
      spokeAt = 0;
      if (conversations?.replying) {
        cutting = true;
        conversations.cancelReply();
      }
    },
    engine: () => voice.view?.config.stt.engine ?? 'openai',
    language: () => (voice.view?.config.language === 'en' ? 'en-US' : 'es-AR'),
  };

  /** Envía lo dictado con el panel oculto; si no se puede, lo deja en el campo y lo avisa por voz. */
  async function sendSpoken(value: string) {
    if (conversations && !conversations.replying && await conversations.send(value)) return;
    chat = [chat.trim(), value].filter(Boolean).join(' ');
    void voice.speak(t('voice.sendFailed'));
  }

  /**
   * Ocultar el panel no apaga la escucha activa: solo la apaga la persona. Un dictado suelto sí se
   * corta. Un mensaje a medio dictar sigue aparte y el campo recupera el borrador que tenía.
   */
  function panelHidden() {
    if (!listener.handsFree) return listener.stop();
    if (listener.mode !== 'dictate' || detached) return;
    chat = dictationBase;
    detached = true;
  }

  /** Al volver a mostrarse, el mensaje que se esté dictando pasa a verse en el campo. */
  function panelShown() {
    if (listener.mode !== 'dictate' || !detached || listener.status === 'transcribing') return;
    detached = false;
    dictationBase = chat.trim();
  }

  /** Micrófono: empieza a dictar; con el dictado en curso, lo termina y deja el texto listo en el campo. */
  async function toggleMic() {
    voice.error = '';
    if (listener.mode === 'dictate') {
      await listener.finishDictation();
      if (!listener.active) {
        await tick();
        chatField?.focus();
      }
      return;
    }
    voice.stopSpeaking();
    await voice.load(); // el motor pudo cambiarse en Ajustes
    await listener.dictate(hooks);
  }

  /** Escucha activa: espera la frase configurada y entonces abre un mensaje. */
  async function toggleListening() {
    voice.error = '';
    if (listener.active) return listener.stop();
    await voice.load();
    await listener.listen(hooks);
    // Los nombres de las salidas solo se ven con el micrófono ya permitido.
    headphones = await usingHeadphones();
  }

  /** Cada chat conserva lo suyo: al cambiar se guarda lo escrito y vuelve lo que tenía el otro. */
  $effect.pre(() => {
    const next = conversations?.selected ?? '';
    if (!conversations?.ready) return;
    untrack(() => {
      if (next === chatOf) return;
      // Lo escrito antes de leer la lista, o en un chat que se crea al enviarlo, sigue en el campo.
      const carried = chatOf === undefined || (chatOf === '' && conversations?.sending);
      if (!carried) {
        // Lo que se está dictando acompaña a la persona; en el chat anterior queda lo que ya había.
        const dictating = listener.mode === 'dictate' && !detached;
        unsent.set(chatOf!, dictating ? dictationBase : chat);
        chat = unsent.get(next) ?? '';
        if (dictating) dictationBase = chat.trim();
      }
      unsent.delete(next);
      chatOf = next;
    });
  });
  /** El último mensaje falló y su burbuja ya dice por qué: no hace falta repetirlo al pie. */
  const explained = $derived.by(() => {
    const last = conversations?.messages.at(-1);
    return last?.status === 'failed' && !!last.error_code && last.error_code === conversations?.error && !conversations.later ? last.id : undefined;
  });
  const syncError = (code: string) => lookup(`error.${code}`, undefined, t('error.unknown'));

  onMount(() => {
    let stopSize = () => {};
    let stopAgent = () => {};
    const stopLanguage = watchLanguage();
    if (native) {
      void voice.load();
      void restorePanelSize();
      void syncUiFromHost();
      void watchAgent((tab) => openSettingsTab(tab as SettingsTab)).then((stop) => { if (closed) stop(); else stopAgent = stop; });
      // Sin la lectura no hay aviso; Ajustes la vuelve a pedir y ahí sí muestra el fallo.
      void loadShortcuts().catch(() => {});
      stopSize = watchPanelSize();
    }
    let current: TaskSync | undefined;
    let currentChats: ConversationSync | undefined;
    let closed = false;
    void (async () => {
      let tasks: TaskApi = nativeTaskApi;
      let reviews: ReviewApi = nativeReviewApi;
      let chats: ConversationApi = nativeConversationApi;
      if (!native) {
        const demo = (await import('./task-demo')).createDemoBackend();
        tasks = demo.tasks;
        reviews = demo.review;
        chats = demo.conversations;
      }
      if (closed) return;
      review = reviews;
      void reviews.getSettings().then((view) => {
        if (closed) return;
        settings = view;
        if (view.settings) setLanguage(view.settings.language);
      }).catch(() => { hostError = t('error.unknown'); });
      // El oyente de `conversation_message` se registra dentro de `start()`, antes de listar.
      currentChats = new ConversationSync(chats);
      conversations = currentChats;
      void currentChats.start();
      current = new TaskSync(tasks);
      sync = current;
      await current.start();
    })();
    let reported = false;
    const stopShell = watchShell('panel', {
      activity() { /* el panel proyecta tareas persistidas; el avatar recibe su estado del host */ },
      visibility(value) {
        const reopened = value && !visible;
        if (!value) panelHidden();
        else if (reopened) panelShown();
        visible = value;
        // El primer aviso llega con el panel ya a la vista: no deshace lo que la persona abrió mientras cargaba.
        const touched = !reported && (currentView !== 'chat' || historyOpen);
        reported = true;
        if (reopened && !touched) {
          currentView = 'chat';
          historyOpen = false;
          // UX-01: con el atajo, el campo de escritura queda listo.
          void tick().then(() => chatField?.focus());
        }
      },
      error() { hostError = t('host.connect'); },
    });
    const stopMotion = watchReducedMotion((value) => reduced = value);
    const stopMicRequest = watchStopListening(() => listener.stop());
    // Una propuesta de automatización queda escrita en el chat: la persona decide si la envía.
    const compose = (event: Event) => {
      currentView = 'chat';
      chat = (event as CustomEvent<string>).detail;
      void tick().then(() => chatField?.focus());
    };
    window.addEventListener('boetos:compose', compose);
    // Push-to-talk (atajo global): mantener apretado dicta; al soltar, se envía lo dicho.
    const stopTalk = native
      ? listen<{ pressed: boolean }>('push_to_talk', ({ payload }) => {
          if (payload.pressed) {
            voice.error = '';
            void listener.dictate(hooks);
          } else void listener.finishAndSend();
        })
      : undefined;
    // Un agente abrió un chat nuevo o pidió decir algo en voz alta.
    const stopInbox = native
      ? listen<{ conversation_id: string | null; speak: string | null }>('agent_inbox', ({ payload }) => {
          if (payload.conversation_id) void conversations?.refresh();
          if (payload.speak && voice.view) void voice.speak(payload.speak);
        })
      : undefined;
    // Un celular (o esta PC, al deshacerlo) cambió cuándo pide permiso un chat.
    const stopRemote = native
      ? listen(REMOTE_CHANGED_EVENT, () => void conversations?.refresh())
      : undefined;
    return () => {
      void stopRemote?.then((stop) => stop());
      void stopInbox?.then((stop) => stop());
      void stopTalk?.then((stop) => stop());
      closed = true;
      window.removeEventListener('boetos:compose', compose);
      listener.stop();
      stopSize();
      stopLanguage();
      stopAgent();
      current?.stop();
      currentChats?.stop();
      stopShell();
      stopMotion();
      stopMicRequest();
    };
  });

  /** Borrador del chat a la vista o, si ese no responde, el de otro que sí. */
  const working = $derived(conversations?.replying ? conversations.draft : Object.values(conversations?.drafts ?? {})[0]);
  /** El avatar refleja la respuesta: razonando, escribiendo o usando una herramienta. */
  /** Un objetivo avanzando solo también mueve al avatar. */
  let goalRunning = $state(false);
  $effect(() => {
    if (!native) return;
    setChatPhase(voice.speaking ? 'speaking' : working !== undefined ? chatPhaseOf(working) : goalRunning ? 'thinking' : 'idle');
  });
  /** Cada fragmento nuevo hace «teclear» al avatar mientras escribe. */
  $effect(() => { if (native && working) publishDemoFragment(); });

  /** El avatar cambia a «escuchando» mientras el micrófono esté abierto. */
  $effect(() => { if (native) setListening(listener.active); });
  $effect(() => {
    const refresh = () => void usingHeadphones().then((value) => { headphones = value; });
    navigator.mediaDevices?.addEventListener?.('devicechange', refresh);
    return () => navigator.mediaDevices?.removeEventListener?.('devicechange', refresh);
  });

  /** La vista sigue lo último. Subir a leer la suelta; volver abajo, enviar o cambiar de chat la retoma. */
  let following = $state(true);
  let jump = 0;
  let locating = $state(false);
  const toBottom = () => scroller?.scrollTo({ top: scroller.scrollHeight });
  function scrolled() {
    if (!scroller || locating || conversations?.later) return;
    following = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 48;
    if (!following && scroller.scrollTop < 400) void showEarlier();
  }
  /** Agrega mensajes anteriores, una tanda chica por cuadro, sin mover lo que se está leyendo. */
  let growing = false;
  /** Mensajes por tanda: empieza en uno y se ajusta a lo que este equipo dibuja en `BATCH_MS`. */
  let batch = 1;
  const BATCH_MS = 16;
  async function showEarlier() {
    if (growing || !scroller || !conversations?.earlier) return;
    growing = true;
    const chat = conversations.selected;
    const request = jump;
    try {
      // Volver arriba durante la carga no avisa de nuevo: se sigue mientras el borde esté cerca.
      const from = conversations.earlier;
      while (scroller && conversations.earlier && conversations.selected === chat && request === jump
        && (from - conversations.earlier < PAGE || scroller.scrollTop < 400)) {
        const { scrollTop, scrollHeight } = scroller;
        const start = performance.now();
        conversations.showEarlier(batch);
        await tick();
        if (!scroller || request !== jump || conversations.selected !== chat) break;
        scroller.scrollTop = scrollTop + scroller.scrollHeight - scrollHeight;
        const each = (performance.now() - start) / batch;
        batch = Math.max(1, Math.min(STEP, batch + 1, Math.floor(BATCH_MS / each)));
        await new Promise(requestAnimationFrame);
      }
    } finally { growing = false; }
  }
  $effect(() => {
    void conversations?.selected;
    if (!untrack(() => locating)) following = true;
  });
  /** Mantiene visible lo último de la conversación al llegar mensajes o fragmentos. */
  $effect(() => {
    void conversations?.messages.length;
    void conversations?.draft;
    void conversations?.selected;
    if (currentView !== 'chat' || !untrack(() => following && !locating && !conversations?.later)) return;
    // Tras decidir una tarjeta puede quedar otra arriba: no se mueve lo que se está leyendo.
    const last = conversations?.messages.at(-1);
    if (last && resolutionOf(last.content) && !conversations?.replying) return;
    void tick().then(toBottom);
  });

  if (native) startOrchestra();
  const liveRuns = $derived(
    (orchestra.view?.runs ?? []).filter((run) => run.state === 'queued' || run.state === 'running').length);

  /** Actividad: el mismo botón entra y sale de la vista de subagentes y tareas. */
  function toggleActivity() {
    historyOpen = false;
    void navigate(currentView === 'activity' ? 'chat' : 'activity');
  }

  async function navigate(view: View) {
    if (view === currentView) return;
    const request = ++navigation;
    if (view === 'settings') {
      settingsModule ??= import('./Settings.svelte');
      settingsVisited = true;
    }
    const apply = async () => {
      if (request !== navigation) return;
      currentView = view;
      await tick();
    };
    if (!reduced && document.startViewTransition) {
      const transition = document.startViewTransition(apply);
      await transition.finished.catch(() => {});
    } else {
      await apply();
      if (!reduced) {
        viewport?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: duration.base, easing: ease.out });
      }
    }
    if (request === navigation && view === 'chat') chatField?.focus();
  }

  /** Ajustes: el mismo botón entra y sale; `tab` abre directamente una pestaña. */
  function toggleSettings(tab?: SettingsTab) {
    historyOpen = false;
    settingsTab = tab;
    void navigate(currentView === 'settings' && !tab ? 'chat' : 'settings');
  }

  function openSettingsTab(tab: SettingsTab) {
    historyOpen = false;
    settingsTab = tab;
    if (currentView !== 'settings') void navigate('settings');
  }

  async function startConversation() {
    historyOpen = false;
    jump++;
    locating = false;
    conversations?.startNew();
    await navigate('chat');
    chatField?.focus();
  }

  /** Chat en blanco dentro de un proyecto; se crea al enviar el primer mensaje. */
  async function openProjectChat(project: string) {
    await startConversation();
    await conversations?.setProject(project);
  }

  /** Abre el chat; una coincidencia de contenido además revela y enfoca ese mensaje. */
  async function pickConversation(id: string, messageId?: string) {
    const request = ++jump;
    historyOpen = false;
    locating = !!messageId;
    await conversations?.select(id);
    if (request !== jump) return;
    if (!messageId) conversations?.showLatest();
    const found = messageId && conversations?.selected === id && conversations.showMatch(messageId);
    await navigate('chat');
    await tick();
    if (request !== jump) return;
    const message = found ? document.getElementById(`chat-message-${messageId}`) : undefined;
    following = !message;
    if (message) {
      message.scrollIntoView({ block: 'center' });
      message.focus({ preventScroll: true });
    } else {
      toBottom();
      chatField?.focus();
    }
    locating = false;
  }

  function toggleHistory() {
    historyOpen = !historyOpen;
  }

  /** Estado (pendiente, respondido o descartado) de cada bloque de preguntas del chat abierto. */
  const blockStatus = $derived(blockStatuses(conversations?.messages ?? []));

  const proposalStatus = $derived(proposalStatuses(conversations?.messages ?? []));
  /** Lo que ya se decidió manda aunque el mensaje con la decisión todavía no esté guardado. */
  const proposalOf = (id: string): ProposalStatus | undefined => {
    const resolution = conversations?.decided[id];
    return resolution ? { status: 'resolved', resolution } : proposalStatus.get(id);
  };
  const approval = $derived(conversations?.approval ?? orchestra.view?.default_approval ?? 'semi_automatic');

  /**
   * La persona decide una propuesta del agente, también mientras él sigue escribiendo: el host la
   * aplica en el momento y el resultado vuelve al agente como mensaje. Si venció, se informa igual
   * para que la repita. Devuelve `false` si la tarjeta sigue pendiente.
   */
  async function resolveProposal(block: ProposalBlock, decision: ProposalButton, secrets: Record<string, string>, assign: boolean): Promise<boolean> {
    const conversationId = conversations?.selected;
    if (!conversations || !conversationId) return false;
    let result: { ok: boolean; text: string; stopped?: boolean } = { ok: false, text: t('proposal.failed') };
    try {
      result = await invoke<typeof result>('proposal_resolve', { conversationId, id: block.id, decision, secrets, assign });
    } catch (error) {
      if (error === 'missing_secret' || error === 'invalid') return false;
      if (error === 'expired') result = { ok: false, text: t('proposal.expired') };
    }
    await conversations.resolve(conversationId, { proposal: block.id, decision, ok: result.ok, text: result.text, stopped: result.stopped || undefined });
    return true;
  }

  /** Detiene el comando que corre en el chat elegido, lo haya aprobado la persona acá o en el teléfono. */
  function stopCommand() {
    void invoke('chat_cancel', { conversationId: conversations?.selected }).catch(() => {});
  }

  /** Deshace un cambio de ajuste del agente. */
  async function undoChange(changeId: string): Promise<boolean> {
    try {
      return (await invoke<{ ok: boolean }>('setting_undo', { changeId })).ok;
    } catch { return false; }
  }

  /**
   * Envía de una vez las respuestas de un bloque de preguntas como mensaje de la persona;
   * el agente sigue a partir de ellas. Devuelve `false` si no se pudo (respuesta en curso o error).
   */
  async function sendAnswers(answers: AnswerBlock): Promise<boolean> {
    if (!conversations || conversations.sending || conversations.replying) return false;
    return conversations.send(answersMessage(answers));
  }

  async function sendMessage(event?: SubmitEvent) {
    event?.preventDefault();
    const text = chat;
    const images = attachments.items.map((item) => item.data);
    if ((!text.trim() && !images.length) || !conversations || conversations.sending || conversations.replying) return;
    if (images.length && attachments.vision === 'no') return;
    following = true;
    if (await conversations.send(text, images, t('images.title'))) {
      attachments.clear();
      // Lo enviado sale de su chat, aunque ya se esté mirando otro.
      if (chat === text) chat = '';
      for (const [id, kept] of unsent) if (kept === text) unsent.delete(id);
      await tick();
      chatField?.focus();
    }
  }

  /** Enter envía; Mayús+Enter agrega una línea. La composición con IME no se interrumpe. */
  function composerKey(event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    void sendMessage();
  }

  async function dismiss() {
    try {
      await hidePanel();
    } catch {
      hostError = t('host.hide');
    }
  }

  function escape(event: KeyboardEvent) {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    // Con una confirmación abierta, Escape solo la cancela.
    if (document.querySelector('dialog:modal')) return;
    if (historyOpen) {
      historyOpen = false;
      historyButton?.focus();
      event.preventDefault();
      return;
    }
    if (native && !document.querySelector('dialog:modal')) void dismiss();
  }

  /** Cierra el historial al hacer clic fuera de él. */
  function outside(event: PointerEvent) {
    if (!historyOpen) return;
    const target = event.target as Element;
    if (!target.closest('.history-panel') && !target.closest('[data-history-toggle]') && !target.closest('dialog')) historyOpen = false;
  }
</script>

<svelte:window onkeydown={escape} onpointerdown={outside}/>

{#if native}<ResizeGrips />{/if}

<div class="workspace" class:shown={visible} data-motion={!reduced}>
  <header class="top" data-tauri-drag-region={native ? '' : undefined}>
    <div class="brand" data-tauri-drag-region={native ? '' : undefined}>
      <span class="brand-mark" aria-hidden="true" data-tauri-drag-region={native ? '' : undefined}><AppMark size={26} /></span>
      <span data-tauri-drag-region={native ? '' : undefined}>Boetos</span>
    </div>
    <div class="tools">
      <button class="icon-btn" title={t('conv.new')} aria-label={t('conv.new')} data-testid="panel:new-conversation"
        onclick={startConversation}><Icon name="plus" /></button>
      <button class="icon-btn activity-btn" title={t('panel.history')} aria-label={t('panel.history')} data-testid="panel:history-toggle"
        data-history-toggle aria-expanded={historyOpen} aria-controls="history-panel" bind:this={historyButton}
        onclick={toggleHistory}><Icon name="history" />{#if Object.keys(conversations?.unread ?? {}).length}<span class="live-dot" data-testid="panel:unread"
          role="img" aria-label={t('conv.unread')}></span>{/if}</button>
      {#if native}
        <button class="icon-btn activity-btn" title={t('panel.activity')} aria-label={t('panel.activity')} data-testid="panel:activity"
          aria-pressed={currentView === 'activity'} onclick={toggleActivity}>
          <Icon name="activity" />{#if liveRuns}<span class="live-dot" data-testid="panel:live-count">{liveRuns}</span>{/if}
        </button>
      {/if}
      {#if native}
        <button class="icon-btn" title={t('nav.workflows')} aria-label={t('nav.workflows')} data-testid="panel:workflows"
          onclick={() => void invoke('open_workflows', { workflowId: null })}><Icon name="workflow" /></button>
      {/if}
      <button class="icon-btn" title={t('nav.settings')} aria-label={t('nav.settings')} data-testid="panel:tab-settings"
        aria-pressed={currentView === 'settings'} onclick={() => toggleSettings()}><Icon name="settings" /></button>
      {#if native}
        <button class="icon-btn" title={t('top.hide')} aria-label={t('top.hide')} data-testid="panel:close"
          onclick={dismiss}><Icon name="close" /></button>
      {/if}
    </div>
  </header>

  {#if hostError}<p class="host-error" role="alert">{hostError}</p>{/if}
  {#if unregistered() && currentView !== 'settings'}
    <p class="host-error" role="alert" data-testid="panel:shortcut-warning">{t('shortcut.warning')}
      <button type="button" class="secondary" onclick={() => openSettingsTab('system')}>{t('shortcut.open')}</button>
    </p>
  {/if}

  {#if historyOpen && conversations}
    <ConversationHistory {conversations} onopen={pickConversation} />
  {/if}

  <main bind:this={viewport}>
    {#if currentView === 'chat'}
      <section class="chat" aria-label={t('panel.chat')}
        ondragover={(event) => { if (native && event.dataTransfer?.types.includes('Files')) event.preventDefault(); }}
        ondrop={(event) => attachFrom(event, event.dataTransfer)}>
        <WorkflowPauses />
        <p class="sr-only" role="status" data-testid="panel:announce">{conversations?.replying ? t('conv.thinking') : announced}</p>
        <div class="messages-scroll" bind:this={scroller} onscroll={scrolled}>
          {#if conversations?.messages.length || conversations?.replying}
            {#if conversations?.earlier}
              <button type="button" class="earlier" data-testid="panel:earlier" onclick={showEarlier}>{t('conv.earlier')}</button>
            {/if}
            <ul class="messages" data-testid="panel:message-list">
              {#each conversations?.rows ?? [] as { key, message, version } (key)}
                {const incomplete = $derived(message?.status === 'stopped' || message?.status === 'failed')}
                <li data-role={message?.role ?? 'assistant'} class={{ 'reply-draft': !message }} aria-busy={message ? undefined : 'true'}
                  id={message ? `chat-message-${message.id}` : undefined} tabindex="-1"
                  data-testid={message ? undefined : 'panel:chat-draft'}>
                  {#if message && incomplete}
                    <p class="reply-status" data-testid="panel:reply-status">
                      {t(message.status === 'stopped' ? 'conv.stopped' : 'conv.failed')}
                    </p>
                    {#if message.status === 'failed'}
                      <div class="reply-failure" data-testid="panel:reply-failure">
                        <p>{syncError(message.error_code ?? 'unknown')}</p>
                        {#if native && ['chat_empty_reply', 'chat_tool_call', 'chat_incomplete', 'chat_blocked'].includes(message.error_code ?? '')}
                          <button type="button" class="link" onclick={() => openSettingsTab('provider')}>{t('conv.changeModel')}</button>
                        {/if}
                        {#if message.id === explained && conversations?.errorDetail}
                          <details class="error-detail" data-testid="panel:error-detail"><summary>{t('conv.errorDetail')}</summary><code>{conversations.errorDetail}</code></details>
                        {/if}
                      </div>
                    {/if}
                  {/if}
                  {#if !message && !conversations?.draft}
                    <p class="content">{t('conv.thinking')}</p>
                  {:else if message && incomplete && !message.content.trim()}
                    <!-- No llegó a escribir nada: alcanza con lo de arriba. -->
                  {:else if !message || message.role === 'assistant'}
                    <div class="content md"><RichContent source={message?.content ?? conversations?.draft ?? ''} running={!message} statusOf={(id) => blockStatus.get(id)}
                      onanswer={incomplete || conversations?.replying ? undefined : sendAnswers}
                      {proposalOf} onresolve={native ? resolveProposal : undefined}
                      onmemory={pickConversation}
                      onfollow={(title) => { chat = t('briefing.about', { title }); chatField?.focus(); }}
                      onpropose={(message) => { chat = message; chatField?.focus(); }}
                      onundo={native ? undoChange : undefined}
                      oncapture={native ? lookAtScreen : undefined}/></div>
                  {:else if resolutionOf(message.content)}
                    <ResolutionCard resolution={resolutionOf(message.content)!} />
                  {:else if answersOf(message.content)}
                    <AnswerCard answers={answersOf(message.content)!} />
                  {:else}
                    {const sent = $derived(splitImages(message.content))}
                    {#if sent.images.length && conversations?.selected}
                      <MessageImages conversationId={conversations.selected} images={sent.images}
                        onagain={(image) => void attachments.add([image])} />
                    {/if}
                    {#if /(^|\n) {0,3}(`{3,}|~{3,})/.test(sent.text)}
                      <div class="content md"><Markdown source={sent.text} copyCode /></div>
                    {:else if sent.text}
                      <p class="content">{sent.text}</p>
                    {/if}
                  {/if}
                  {#if message}
                    <div class="bubble-tools">
                      {#if message.content}<CopyButton label={t('copy.message', { ordinal: message.ordinal })} text={() => conversationMessageMarkdown(message.content)} />{/if}
                      {#if message.role === 'assistant' && !incomplete && native && voice.view}
                        <button type="button" class="icon-btn mini" data-testid="panel:message-play"
                          title={voice.speakingId === message.id ? t('voice.stopSpeaking') : t('voice.play')}
                          aria-label={voice.speakingId === message.id ? t('voice.stopSpeaking') : t('voice.play')}
                          aria-pressed={voice.speakingId === message.id}
                          onclick={() => voice.speakingId === message.id ? voice.stopSpeaking() : voice.speak(message.content, message.id)}>
                          <Icon name={voice.speakingId === message.id ? 'stop' : 'play'} size={14} />
                        </button>
                      {/if}
                      {#if version}
                        <Btn icon="back" label={t('conv.previousVersion')} size={14} class="mini" type="button" disabled={version.index === 0}
                          onclick={() => conversations?.showVersion(version.ids[version.index - 1])} />
                        <span class="reply-status" aria-live="polite">{t('conv.version', { current: version.index + 1, total: version.ids.length })}</span>
                        <Btn icon="forward" label={t('conv.nextVersion')} size={14} class="mini" type="button" disabled={version.index === version.ids.length - 1}
                          onclick={() => conversations?.showVersion(version.ids[version.index + 1])} />
                      {/if}
                      {#if repeatable && (message.id === repeatable.id || (repeatable.reply_to && message.reply_to === repeatable.reply_to))}
                        <button type="button" class="reply-version" data-testid="panel:reply-repeat"
                          disabled={conversations?.replying || conversations?.sending} onclick={() => repeatReply(repeatable)}>
                          {t(repeatable.role === 'assistant' && repeatable.status === 'complete' ? 'conv.regenerate' : 'conv.retry')}
                        </button>
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
            {#if conversations?.later}
              <button type="button" class="earlier" onclick={() => conversations?.showLater()}>{t('conv.later')}</button>
            {/if}
          {:else if conversations?.loadFailed}
            <div class="load-failed" role="alert" data-testid="panel:load-failed">
              <p>{t('conv.loadFailed')}</p>
              <Btn icon="refresh" label={t('conv.retry')} variant="outline" data-testid="panel:load-retry" onclick={() => conversations?.reload()} />
            </div>
          {:else if !conversations?.loading}
            <div class="empty-chat" aria-hidden="true"><Character pose={animationFor(idle)} visible={false} reduced/></div>
          {/if}
        </div>
        {#if !following && conversations?.messages.length}
          <div class="to-latest"><button type="button" class="icon-btn" title={t('conv.latest')} aria-label={t('conv.latest')}
            data-testid="panel:to-latest" onclick={async () => { conversations?.showLatest(); following = true; await tick(); toBottom(); }}><Icon name="down" size={16} /></button></div>
        {/if}

        {#if conversations?.error && !explained}
          <p class="host-error inline" role="alert">{syncError(conversations.error)}</p>
          {#if conversations.errorDetail}
            <details class="error-detail" data-testid="panel:error-detail"><summary>{t('conv.errorDetail')}</summary><code>{conversations.errorDetail}</code></details>
          {/if}
        {/if}
        {#if voice.error}
          <p class="host-error inline" role="alert" data-testid="panel:voice-error">{lookup(`voice.err.${voice.error}`, undefined, t('voice.err.unknown'))}</p>
        {/if}
        {#if listener.active}
          <p class="listen-status" role="status" data-testid="panel:listen-status" data-status={listener.status}>
            {listener.status === 'wake' ? t('voice.status.wake', { phrase: listener.phrase })
              : listener.status === 'retrying' ? t('voice.status.retrying')
              : listener.status === 'transcribing' ? t('voice.status.transcribing')
              : listener.status === 'hearing' ? t('voice.status.hearing') : t('voice.status.dictating')}
          </p>
        {/if}
        {#if native}<ChatGptStrip failure={conversations?.error} />{/if}
        {#if conversations?.selected && orchestra.view?.commands?.includes(conversations.selected)}
          <p class="listen-status command-status" role="status" data-testid="panel:command-running">
            {t('conv.commandRunning')}
            <button type="button" class="icon-btn mini" title={t('conv.stop')} aria-label={t('conv.stop')}
              data-testid="panel:command-stop" onclick={stopCommand}><Icon name="stop" size={14} /></button>
          </p>
        {/if}
        {#if captured}
          <CaptureDialog url={captured} onclose={() => (captured = '')} onattach={(image) => void attachments.add([image])} />
        {/if}
        <AttachmentStrip {attachments} />
        <form class="composer" onsubmit={sendMessage}>
          <label class="sr-only" for="chat-input">{t('conv.placeholder')}</label>
          <textarea id="chat-input" bind:this={chatField} bind:value={chat} rows="1"
            placeholder={t('conv.placeholder')} onkeydown={composerKey}
            onpaste={(event) => attachFrom(event, event.clipboardData)}></textarea>
          {#if native}
            <input type="file" accept="image/*" multiple hidden bind:this={picker} data-testid="panel:attach-input"
              onchange={(event) => { void attachments.add([...(event.currentTarget.files ?? [])]); event.currentTarget.value = ''; }} />
            <button type="button" class="icon-btn" data-testid="panel:attach" title={t('images.attach')} aria-label={t('images.attach')}
              onclick={() => picker?.click()}><Icon name="image" /></button>
            <button type="button" class="icon-btn" data-testid="panel:capture-screen" title={t('capture.button')} aria-label={t('capture.button')}
              onclick={lookAtScreen}><Icon name="screen" /></button>
            {#if listenPrefs.wakePhrase.trim() || listener.handsFree}
              <button type="button" class="icon-btn" class:listening={listener.handsFree} data-testid="panel:chat-listen"
                title={listener.handsFree ? t('voice.listenOff') : t('voice.listenOn', { phrase: listenPrefs.wakePhrase })}
                aria-label={listener.handsFree ? t('voice.listenOff') : t('voice.listenOn', { phrase: listenPrefs.wakePhrase })}
                aria-pressed={listener.handsFree} onclick={toggleListening}><Icon name="listen" /></button>
            {/if}
            <button type="button" class="icon-btn" class:recording={listener.mode === 'dictate'} data-testid="panel:chat-mic"
              title={listener.mode === 'dictate' ? t('voice.stopRecording') : t('voice.record')}
              aria-label={listener.mode === 'dictate' ? t('voice.stopRecording') : t('voice.record')} aria-pressed={listener.mode === 'dictate'}
              disabled={listener.status === 'transcribing' && listener.mode !== 'dictate'} onclick={toggleMic}><Icon name={listener.status === 'transcribing' ? 'clock' : 'mic'} /></button>
          {/if}
          {#if voice.speaking}
            <button type="button" class="icon-btn" title={t('voice.stopSpeaking')} aria-label={t('voice.stopSpeaking')}
              data-testid="panel:voice-stop" onclick={() => voice.stopSpeaking()}><Icon name="volume" /></button>
          {/if}
          {#if conversations?.replying}
            <button type="button" class="icon-btn solid" title={t('conv.stop')} aria-label={t('conv.stop')}
              data-testid="panel:chat-stop" onclick={() => conversations?.cancelReply()}><Icon name="stop" /></button>
          {:else}
            <button class="icon-btn solid" title={t('conv.send')} aria-label={t('conv.send')} data-testid="panel:chat-send"
              disabled={(!chat.trim() && !attachments.items.length) || (attachments.items.length > 0 && attachments.vision === 'no') || conversations?.sending}><Icon name="send" /></button>
          {/if}
        </form>
        {#if native}
          <div class="chat-approval">
            <ProjectSelect value={conversations?.project ?? null} projects={orchestra.view?.projects ?? []} testid="panel:project"
              onchange={(project) => void conversations?.setProject(project)} />
            {#if conversations?.selected}
              {#key conversations.selected}
                <GoalDialog conversationId={conversations.selected} project={!!conversations.project} onactive={(value) => (goalRunning = value)} />
                <ChatMemoryDialog conversationId={conversations.selected} />
              {/key}
            {/if}
            <ApprovalSelect value={approval} hint testid="panel:approval" onchange={(level) => void conversations?.setApproval(level)} />
          </div>
        {/if}
      </section>
    {/if}
    {#if currentView === 'activity'}
      <Activity />
    {/if}
    {#if settingsVisited}
      <div class="settings-host" hidden={currentView !== 'settings'}>
        {#await settingsModule}
          <p class="loading">{t('settings.loading')}</p>
        {:then module}
          {#if module && review}
            <module.default {review} view={settings} onchange={(view) => settings = view}
              {visible} {reduced} initialTab={settingsTab} openConversation={pickConversation} {openProjectChat}>
              {#snippet reviewTool()}
                <ReviewPane {review} {sync} {settings} {conversations} onsettings={() => openSettingsTab('review')}/>
              {/snippet}
            </module.default>
          {:else}
            <p class="loading">{t('settings.loading')}</p>
          {/if}
        {:catch}
          <p class="loading" role="alert">{t('error.unknown')}</p>
        {/await}
      </div>
    {/if}
  </main>
  <ConfirmDialog />
</div>

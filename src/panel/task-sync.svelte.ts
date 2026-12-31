import type { ActivityEvent } from '../shared/task-ipc/ActivityEvent';
import type { Attempt } from '../shared/task-ipc/Attempt';
import type { AttemptState } from '../shared/task-ipc/AttemptState';
import type { StreamChunk } from '../shared/task-ipc/StreamChunk';
import type { Task } from '../shared/task-ipc/Task';
import type { TaskHistoryCursor } from '../shared/task-ipc/TaskHistoryCursor';
import type { StartTaskInput } from '../shared/task-ipc/StartTaskInput';
import { TASK_SCHEMA_VERSION, errorCode, type TaskApi } from './task-api';

export const isTerminal = (state: AttemptState) => !['queued', 'running', 'cancelling'].includes(state);
export const lastAttempt = (task: Task): Attempt | undefined => task.attempts[task.attempts.length - 1];

/** Orders tasks oldest first with the same tie-breaker as the repository. */
const byCreation = (a: Task, b: Task) => a.created_at.localeCompare(b.created_at) || a.id.localeCompare(b.id);

/**
 * Proyecta el estado persistido del host. Protocolo: oyentes primero, snapshot después;
 * los eventos con `seq` <= cursor se descartan, los siguientes se aplican en orden y un salto
 * (o `task_activity_resync`) vuelve a pedir el snapshot. Los fragmentos son sólo borrador.
 */
export class TaskSync {
  tasks = $state<Task[]>([]);
  drafts = $state<Record<string, string>>({});
  ready = $state(false);
  error = $state<string | undefined>();
  /** Último mensaje localizable (message_key + message_args) de cada intento. */
  messages = $state<Record<string, { key: string; args: unknown }>>({});
  pending = $state(false);
  historyBefore = $state<TaskHistoryCursor>();
  historyPending = $state(false);

  #api: TaskApi;
  #cursor = 0;
  #snapshotTurn = 0;
  #loading = false;
  #again = false;
  #queue: ActivityEvent[] = [];
  #chunks: Record<string, string> = {};
  #frame = 0;
  #closed = false;
  #stops: (() => void)[] = [];

  constructor(api: TaskApi) {
    this.#api = api;
  }

  get active(): Task | undefined {
    return this.tasks.find((task) => {
      const attempt = lastAttempt(task);
      return attempt && !isTerminal(attempt.state);
    });
  }

  async start() {
    try {
      this.#stops.push(await this.#api.watchActivity((event) => this.#receive(event), () => this.resync()));
      this.#stops.push(await this.#api.watchStream((chunk) => this.#chunk(chunk)));
      if (this.#closed) return;
      await this.#load();
    } catch {
      this.error = 'sync';
    }
  }

  stop() {
    this.#closed = true;
    cancelAnimationFrame(this.#frame);
    this.#stops.forEach((stop) => stop());
    this.#stops = [];
  }

  resync() {
    if (this.#closed) return;
    if (this.#loading) this.#again = true;
    else void this.#load().catch(() => { this.error = 'sync'; });
  }

  /** Extends the visible history by one page unless a newer event made the response stale. */
  async loadHistory() {
    const before = this.historyBefore;
    if (!before || this.historyPending || this.#loading || this.#closed) return;
    const turn = this.#snapshotTurn;
    this.historyPending = true;
    try {
      const page = await this.#api.getActivity(before);
      if (page.schema_version !== TASK_SCHEMA_VERSION) throw new Error('schema');
      if (this.#closed || turn !== this.#snapshotTurn || page.cursor < this.#cursor) return;
      const known = new Set(this.tasks.map((task) => task.id));
      this.tasks = [...this.tasks, ...page.tasks.filter((task) => !known.has(task.id))].sort(byCreation);
      this.historyBefore = page.history_before;
      this.error = undefined;
    } catch {
      this.error = 'sync';
    } finally {
      this.historyPending = false;
    }
  }

  async #load() {
    this.#loading = true;
    this.#snapshotTurn++;
    try {
      do {
        this.#again = false;
        const snapshot = await this.#api.getActivity();
        if (this.#closed) return;
        if (snapshot.schema_version !== TASK_SCHEMA_VERSION) throw new Error('schema');
        this.tasks = [...snapshot.tasks].sort(byCreation);
        this.historyBefore = snapshot.history_before;
        this.#cursor = snapshot.cursor;
        this.#purgeTerminalDrafts();
        this.ready = true;
        this.error = undefined;
        const queued = this.#queue.sort((a, b) => a.seq - b.seq);
        this.#queue = [];
        for (const event of queued) this.#apply(event);
      } while (this.#again && !this.#closed);
    } finally {
      this.#loading = false;
    }
  }

  #receive(event: ActivityEvent) {
    if (this.#loading || this.#again) this.#queue.push(event);
    else this.#apply(event);
  }

  #apply(event: ActivityEvent) {
    if (event.seq <= this.#cursor) return;
    if (event.seq !== this.#cursor + 1) {
      this.#queue = [];
      if (this.#loading) this.#again = true;
      else this.resync();
      return;
    }
    this.#cursor = event.seq;
    this.messages[event.attempt_id] = { key: event.message_key, args: event.message_args };
    if (event.event_type === 'task_deleted') {
      this.tasks = this.tasks.filter((task) => task.id !== event.task_id);
      return;
    }
    const task = this.tasks.find((item) => item.id === event.task_id);
    const attempt = task?.attempts.find((item) => item.id === event.attempt_id);
    if (!task || !attempt) {
      void this.#refresh(event.task_id);
      return;
    }
    if (isTerminal(attempt.state)) return; // un estado terminal nunca retrocede
    attempt.state = event.state;
    attempt.stage = event.stage;
    if (isTerminal(event.state)) {
      this.#dropDraft(attempt.id);
      void this.#refresh(task.id); // error y resultado sólo llegan con la tarea persistida
    }
  }

  async #refresh(taskId: string) {
    try {
      const fresh = await this.#api.getTask(taskId);
      if (this.#closed) return;
      if (!fresh) {
        this.tasks = this.tasks.filter((task) => task.id !== taskId);
        return;
      }
      const local = this.tasks.find((task) => task.id === taskId);
      for (const attempt of fresh.attempts) {
        const mine = local?.attempts.find((item) => item.id === attempt.id);
        if (mine && isTerminal(mine.state) && !isTerminal(attempt.state)) Object.assign(attempt, mine);
        if (isTerminal(attempt.state)) this.#dropDraft(attempt.id);
      }
      const rest = this.tasks.filter((task) => task.id !== taskId);
      this.tasks = [...rest, fresh].sort(byCreation);
    } catch {
      this.resync();
    }
  }

  #chunk(chunk: StreamChunk) {
    const attempt = this.tasks.flatMap((task) => task.attempts).find((item) => item.id === chunk.attempt_id);
    if (attempt && isTerminal(attempt.state)) return;
    this.#chunks[chunk.attempt_id] = (this.#chunks[chunk.attempt_id] ?? '') + chunk.text;
    if (!this.#frame) {
      this.#frame = requestAnimationFrame(() => {
        this.#frame = 0;
        this.#flush();
      });
    }
  }

  #flush() {
    const batch = this.#chunks;
    this.#chunks = {};
    const known = new Map(this.tasks.flatMap((task) => task.attempts).map((attempt) => [attempt.id, attempt]));
    for (const [id, text] of Object.entries(batch)) {
      const attempt = known.get(id);
      if (attempt && isTerminal(attempt.state)) continue;
      this.drafts[id] = (this.drafts[id] ?? '') + text;
    }
  }

  #dropDraft(attemptId: string) {
    delete this.#chunks[attemptId];
    delete this.drafts[attemptId];
  }

  #purgeTerminalDrafts() {
    for (const attempt of this.tasks.flatMap((task) => task.attempts)) {
      if (isTerminal(attempt.state)) this.#dropDraft(attempt.id);
    }
  }

  async #run(action: () => Promise<{ task_id: string } | AttemptState>) {
    if (this.pending) return undefined;
    this.pending = true;
    this.error = undefined;
    try {
      return await action();
    } catch (error) {
      this.error = errorCode(error) ?? 'unknown';
      return undefined;
    } finally {
      this.pending = false;
    }
  }

  async submit(input: StartTaskInput): Promise<string | undefined> {
    const started = await this.#run(() => this.#api.startTask(crypto.randomUUID(), input));
    return typeof started === 'object' ? started.task_id : undefined;
  }

  /** Reintento de la misma tarea (revisión repetida): `input` viaja sin tocar. */
  async retry(taskId: string, input: StartTaskInput): Promise<string | undefined> {
    const started = await this.#run(() => this.#api.retryTask(taskId, input));
    return typeof started === 'object' ? started.task_id : undefined;
  }

  /** Descarta el último error de acciones locales (p. ej. para ofrecer una tarea nueva). */
  dismiss() {
    this.error = undefined;
  }

  async cancel(task: Task) {
    await this.#run(() => this.#api.cancelTask(task.id));
  }
}

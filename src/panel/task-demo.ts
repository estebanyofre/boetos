// Demo aislada para el navegador: backend en memoria que habla el mismo contrato que el host
// (tareas, ajustes, credenciales y planes de revisión). Sólo se carga con import() fuera de Tauri.
import { publishActivity, publishDemoFragment, type DemoActivity } from '../shared/visual-host';
import type {
  AppSettings, AppSettingsView, Conversation, JsonValue, ManifestFileView, Message, MessageRole,
  OmissionView, ReviewPlanView,
} from '../shared/ipc.generated';
import type { ActivityEvent } from '../shared/task-ipc/ActivityEvent';
import type { Attempt } from '../shared/task-ipc/Attempt';
import type { AttemptState } from '../shared/task-ipc/AttemptState';
import type { Stage } from '../shared/task-ipc/Stage';
import type { StartTaskInput } from '../shared/task-ipc/StartTaskInput';
import type { Task } from '../shared/task-ipc/Task';
import { TASK_SCHEMA_VERSION, type TaskApi } from './task-api';
import type { ConversationApi } from './conversation-api';
import type { ReviewApi } from './review-api';
import { sampleFragments } from './demo';

const terminal = (state: AttemptState) => !['queued', 'running', 'cancelling'].includes(state);
const clone = <T>(value: T): T => structuredClone(value);
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const MAX_PATCH = 1024 * 1024;
const MAX_PLANS = 4;
const MAX_CONTENT_BYTES = 64 * 1024;

/** Clave estable de reintento: el host la deriva del mismo diff, la demo de su texto. */
const retryKeyOf = (patch: string) => {
  let hash = 5381;
  for (let index = 0; index < patch.length; index++) hash = ((hash * 33) ^ patch.charCodeAt(index)) >>> 0;
  return `diff-${hash.toString(36)}`;
};

type DemoFile = ManifestFileView & { binary: boolean; chars: number };
type DemoPlan = { view: ReviewPlanView; files: DemoFile[]; omissions: OmissionView[] };

function parseDiff(patch: string): DemoFile[] {
  const files: DemoFile[] = [];
  let current: DemoFile | undefined;
  for (const line of patch.split('\n')) {
    const header = /^diff --git a\/(.+) b\/(.+)$/.exec(line);
    if (header) {
      current = {
        id: '', path: header[2], change: 'modified', added_lines: 0, removed_lines: 0, truncated: false,
        from_path: header[1] !== header[2] ? header[1] : null, binary: false, chars: 0,
      };
      if (current.from_path) current.change = 'renamed';
      files.push(current);
    } else if (!current) {
      continue;
    } else if (line.startsWith('new file mode')) current.change = 'added';
    else if (line.startsWith('deleted file mode')) current.change = 'deleted';
    else if (line.startsWith('Binary files') || line.startsWith('GIT binary patch')) current.binary = true;
    else if (line.startsWith('+') && !line.startsWith('+++')) { current.added_lines++; current.chars += line.length; }
    else if (line.startsWith('-') && !line.startsWith('---')) { current.removed_lines++; current.chars += line.length; }
  }
  return files;
}

const LOCKFILE = /(^|\/)(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|Cargo\.lock)$/;
const MINIFIED = /\.min\.(js|css)$/;
const tokensOf = (file: DemoFile) => Math.max(1, Math.ceil((file.chars + 40) / 4));

export function createDemoBackend(): { tasks: TaskApi; review: ReviewApi; conversations: ConversationApi } {
  // --- Ajustes y credenciales -------------------------------------------------------------
  let settings: AppSettings = {
    provider_id: 'demo', endpoint: 'https://api.example.test/v1/chat/completions', model: 'demo-model',
    context_window: 32000, output_mode: 'json_schema', max_completion_tokens: 2000, language: 'es',
  };
  const keys = new Set<string>();
  const view = (): AppSettingsView => ({
    settings: clone(settings), credential_reference: settings.provider_id,
    credential_saved: keys.has(settings.provider_id),
    evaluated_models: [], model_evaluated: false,
  });
  const loopback = (host: string) => host === 'localhost' || host === '127.0.0.1' || host === '[::1]';
  function destinationOf(endpoint: string): ReviewPlanView['destination'] {
    const host = new URL(endpoint).hostname;
    return { kind: loopback(host) ? 'local' : 'remote', endpoint };
  }
  function validReference(reference: string) {
    if (!/^[a-z0-9_-]{1,64}$/.test(reference)) throw 'invalid_reference';
  }

  // --- Planes de revisión -----------------------------------------------------------------
  const plans = new Map<string, DemoPlan>();
  const review: ReviewApi = {
    async getSettings() { return view(); },
    async setSettings(next) {
      let url: URL;
      try { url = new URL(next.endpoint); } catch { throw 'invalid_settings'; }
      const secure = url.protocol === 'https:' || (url.protocol === 'http:' && loopback(url.hostname));
      if (!secure || !/^[a-z0-9_-]{1,64}$/.test(next.provider_id) || !next.model.trim() ||
          !(next.context_window > 0) || !(next.max_completion_tokens > 0)) throw 'invalid_settings';
      settings = clone(next);
      return view();
    },
    async prepareReview(patch, objective) {
      if (!patch.trim() || patch.length > MAX_PATCH) throw 'invalid_patch';
      const text = objective?.trim() || 'Revisar el diff';
      if (text.length > 8192) throw 'invalid_objective';
      const parsed = parseDiff(patch);
      if (!parsed.length) throw 'invalid_patch';
      if (plans.size >= MAX_PLANS) throw 'plans_full';

      const omissions: OmissionView[] = [];
      const kept: DemoFile[] = [];
      for (const file of parsed) {
        if (file.binary) omissions.push({ path: file.path, reason: 'binary', reference: null });
        else if (LOCKFILE.test(file.path)) omissions.push({ path: file.path, reason: 'lockfile', reference: null });
        else if (MINIFIED.test(file.path)) omissions.push({ path: file.path, reason: 'minified', reference: null });
        else kept.push(file);
      }
      kept.forEach((file, index) => { file.id = `F${index + 1}`; });
      const files: ManifestFileView[] = kept.map(({ binary: _binary, chars: _chars, ...rest }) => rest);
      const groupTokens = kept.reduce((sum, file) => sum + tokensOf(file), 0);
      const planId = crypto.randomUUID();
      const planView: ReviewPlanView = {
        plan_id: planId, expires_in_secs: 600, provider: settings.provider_id, model: settings.model,
        prompt_version: 'review-v1', destination: destinationOf(settings.endpoint), context_window: settings.context_window,
        groups: kept.length ? [{ index: 0, estimated_tokens: groupTokens, files }] : [],
        omissions, estimated_tokens: groupTokens,
        task_input: { objective: text, payload: { plan_id: planId }, retry_key: retryKeyOf(patch) },
      };
      plans.set(planId, { view: planView, files: kept, omissions });
      return clone(planView);
    },
    async discardPlan(planId) { plans.delete(planId); },
    async credentialStatus(reference) { validReference(reference); return { saved: keys.has(reference) }; },
    async saveCredential(reference, secret) {
      validReference(reference);
      if (!secret.trim()) throw 'invalid_secret';
      if (secret.length > 4096) throw 'secret_too_long';
      keys.add(reference);
    },
    async deleteCredential(reference) { validReference(reference); keys.delete(reference); },
  };

  // --- Tareas -----------------------------------------------------------------------------
  const tasks: Task[] = [];
  const requests = new Map<string, { objective: string; taskId: string; attemptId: string }>();
  // Pedido original de cada tarea, para validar reintentos (mismo objetivo y `retry_key`).
  const originals = new Map<string, { objective: string; retryKey?: string }>();
  const events = new Set<(event: ActivityEvent) => void>();
  const chunks = new Set<(chunk: { task_id: string; attempt_id: string; text: string }) => void>();
  let seq = 0;
  let active: { task: Task; attempt: Attempt; cancelled: boolean } | undefined;

  const fail = (code: string): never => { throw code; };

  function emit(task: Task, attempt: Attempt) {
    const event: ActivityEvent = {
      seq: ++seq, schema_version: TASK_SCHEMA_VERSION, task_id: task.id, attempt_id: attempt.id,
      event_type: attempt.stage && attempt.state === 'running' ? 'stage_changed' : 'state_changed',
      state: attempt.state, stage: attempt.stage,
      message_key: `task.${attempt.stage ?? attempt.state}`, message_args: {}, created_at: new Date().toISOString(),
    };
    events.forEach((listener) => listener(clone(event)));
    const activity: DemoActivity = { state: attempt.state, stage: attempt.stage };
    void publishActivity(activity);
  }

  function set(task: Task, attempt: Attempt, state: AttemptState, stage: Stage | null = null) {
    attempt.state = state;
    attempt.stage = stage;
    if (terminal(state)) attempt.ended_at = new Date().toISOString();
    emit(task, attempt);
  }

  function buildResult(task: Task, plan: DemoPlan): NonNullable<Attempt['result']> {
    const { files, omissions } = plan;
    const hostile = /html/i.test(task.objective);
    const ref = (file: DemoFile) => `${file.id}:H1`;
    const summary = files.length
      ? `La revisión cubre ${files.length} archivo(s). ${sampleFragments.join('')}${hostile ? ' <img src=x onerror="window.pwned=1"> <script>window.pwned=2</script>' : ''}`
      : 'La selección sólo contenía archivos omitidos; no se envió nada al proveedor.';
    const result: JsonValue = files.length ? {
      language: 'es', summary,
      changes: files.map((file) => ({
        title: hostile ? `<b>Cambios</b> en ${file.path}` : `Cambios en ${file.path}`,
        detail: `Se modificaron ${file.added_lines + file.removed_lines} líneas.`, refs: [ref(file)],
      })),
      risks: [{ detail: 'Conviene revisar los casos límite del primer archivo.', refs: [ref(files[0])] }],
    } : { groups: [] };
    return {
      output_schema_version: 1, summary, result,
      references: files.map((file) => ({
        id: ref(file), path: file.path, old_path: file.from_path ?? file.path, new_path: file.path,
        old_lines: { start: 1, end: Math.max(1, file.removed_lines) }, new_lines: { start: 1, end: Math.max(1, file.added_lines) },
        truncated: false,
      })),
      validation: {
        repair_used: false,
        groups: [{ warnings: /aviso/i.test(task.objective) ? [{ kind: 'discarded_reference', field: 'changes[0]', id: 'F9:H9' }] : [] }],
      },
      omissions: omissions.map((o) => ({ path: o.path, reason: o.reason, reference: o.reference })),
    };
  }

  async function run(task: Task, attempt: Attempt, plan: DemoPlan) {
    const handle = { task, attempt, cancelled: false };
    active = handle;
    const live = () => !handle.cancelled;
    await wait(300);
    for (const [stage, delay] of [['preparing_input', 600], ['sending', 700]] as const) {
      if (!live()) return;
      set(task, attempt, 'running', stage);
      await wait(delay);
    }
    if (!live()) return;
    set(task, attempt, 'running', 'streaming');
    for (const text of sampleFragments) {
      await wait(420);
      if (!live()) return;
      chunks.forEach((listener) => listener({ task_id: task.id, attempt_id: attempt.id, text }));
      publishDemoFragment();
    }
    if (!live()) return;
    set(task, attempt, 'running', 'verifying');
    await wait(600);
    if (!live()) return;
    if (plan.view.destination.kind === 'remote' && !keys.has(plan.view.provider)) {
      attempt.error_code = 'auth_required';
      set(task, attempt, 'failed');
    } else if (/falla/i.test(task.objective)) {
      attempt.error_code = 'provider_unavailable';
      set(task, attempt, 'failed');
    } else {
      attempt.result = buildResult(task, plan);
      set(task, attempt, 'completed');
    }
    active = undefined;
    if (terminal(attempt.state)) void announce(task.id, attempt.id);
  }

  function begin(task: Task, plan: DemoPlan): { task_id: string; attempt_id: string } {
    if (active) fail('busy');
    const attempt: Attempt = {
      id: crypto.randomUUID(), number: task.attempts.length + 1, state: 'queued', stage: null,
      error_code: null, result: null,
      metadata: {
        provider_id: plan.view.provider, model: plan.view.model, prompt_version: plan.view.prompt_version, params: null,
        input_tokens: plan.view.estimated_tokens, output_tokens: null, first_token_ms: null, duration_ms: null,
      },
      created_at: new Date().toISOString(), ended_at: null,
    };
    task.attempts.push(attempt);
    emit(task, attempt);
    void run(task, attempt, plan).finally(() => { if (active?.attempt === attempt) active = undefined; });
    return { task_id: task.id, attempt_id: attempt.id };
  }

  function planOf(input: StartTaskInput): DemoPlan {
    const payload = input.payload;
    const id = typeof payload === 'object' && payload !== null && !Array.isArray(payload) ? payload.plan_id : undefined;
    if (!input.objective.trim() || input.objective.length > 8192 || typeof id !== 'string') return fail('invalid_input');
    return plans.get(id) ?? fail('not_found');
  }

  const taskApi: TaskApi = {
    async startTask(requestId, input) {
      const known = requests.get(requestId);
      if (known) {
        if (known.objective !== input.objective) fail('request_conflict');
        return { task_id: known.taskId, attempt_id: known.attemptId };
      }
      if (active) fail('busy');
      const plan = planOf(input);
      const task: Task = { id: crypto.randomUUID(), objective: input.objective, created_at: new Date().toISOString(), attempts: [] };
      tasks.push(task);
      plans.delete(plan.view.plan_id);
      originals.set(task.id, { objective: input.objective, retryKey: input.retry_key });
      const ids = begin(task, plan);
      requests.set(requestId, { objective: input.objective, taskId: ids.task_id, attemptId: ids.attempt_id });
      return ids;
    },
    async retryTask(taskId, input) {
      const task = tasks.find((item) => item.id === taskId) ?? fail('not_found');
      if (!input.objective.trim() || input.objective.length > 8192) fail('invalid_input');
      if (active) fail('busy');
      const original = originals.get(task.id);
      // Un reintento de revisión repite el mismo diff: mismo objetivo y misma `retry_key`.
      if (!original || original.objective !== input.objective || original.retryKey !== input.retry_key) {
        return fail('retry_input_mismatch');
      }
      const plan = planOf(input);
      plans.delete(plan.view.plan_id);
      return begin(task, plan);
    },
    async cancelTask(taskId) {
      const task = tasks.find((item) => item.id === taskId) ?? fail('not_found');
      const attempt = task.attempts[task.attempts.length - 1];
      if (terminal(attempt.state) || attempt.state === 'cancelling') return attempt.state;
      const handle = active;
      set(task, attempt, 'cancelling');
      if (handle) handle.cancelled = true;
      setTimeout(() => {
        set(task, attempt, 'cancelled');
        if (active === handle) active = undefined;
        void announce(task.id, attempt.id);
      }, 850);
      return 'cancelling';
    },
    async getTask(taskId) {
      const task = tasks.find((item) => item.id === taskId);
      return task ? clone(task) : null;
    },
    async getActivity() {
      return { schema_version: TASK_SCHEMA_VERSION, cursor: seq, tasks: clone(tasks) };
    },
    async watchActivity(onEvent) {
      events.add(onEvent);
      return () => events.delete(onEvent);
    },
    async watchStream(onChunk) {
      chunks.add(onChunk);
      return () => chunks.delete(onChunk);
    },
  };

  // --- Conversaciones -----------------------------------------------------------------------
  const conversations: { conversation: Conversation; messages: Message[] }[] = [];
  const messages = new Set<(message: Message) => void>();
  // Tarea → conversación y avisos ya emitidos (un intento se anuncia una sola vez).
  const attached = new Map<string, string>();
  const announced = new Set<string>();

  function messageRoleAppend(conversationId: string, role: MessageRole, content: string): Message {
    const bucket = conversations.find((item) => item.conversation.id === conversationId);
    if (!bucket) return fail('not_found');
    const message: Message = {
      id: crypto.randomUUID(), conversation_id: conversationId, ordinal: bucket.messages.length + 1,
      role, content, created_at: new Date().toISOString(), status: 'complete', reply_to: null, error_code: null,
    };
    bucket.messages.push(message);
    return clone(message);
  }

  function attemptText(attempt: Attempt): string | undefined {
    switch (attempt.state) {
      case 'completed': return attempt.result?.summary ?? undefined;
      case 'failed': return `No se pudo completar la tarea: ${attempt.error_code ?? 'unknown'}.`;
      case 'cancelled': return 'La tarea se canceló.';
      case 'interrupted': return 'La tarea se interrumpió.';
      default: return undefined;
    }
  }

  function announce(taskId: string, attemptId: string) {
    const conversationId = attached.get(taskId);
    if (!conversationId || announced.has(attemptId)) return;
    const attempt = tasks.find((task) => task.id === taskId)?.attempts.find((item) => item.id === attemptId);
    const content = attempt && attemptText(attempt);
    if (!content) return;
    announced.add(attemptId);
    const message = messageRoleAppend(conversationId, 'assistant', content);
    messages.forEach((listener) => listener(message));
  }

  const conversationApi: ConversationApi = {
    async list() {
      return conversations.map((item) => clone(item.conversation));
    },
    async rename(conversationId, title) {
      const bucket = conversations.find((item) => item.conversation.id === conversationId) ?? fail('not_found');
      title = title.trim();
      if (!title || [...title].length > 200) return fail('invalid_input');
      bucket.conversation.title = title;
      return clone(bucket.conversation);
    },
    async search(query, offset, limit) {
      const words = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
      const terms = words(query);
      if (!terms.length) return [];
      const matches = (text: string) => {
        const tokens = new Set(words(text));
        return terms.every((term) => tokens.has(term));
      };
      return conversations.flatMap(({ conversation, messages }) => {
        const origin = { conversation_id: conversation.id, title: conversation.title };
        const hits = messages
          .filter((message) => message.role !== 'system' && matches(message.content)).reverse()
          .map((message) => ({ ...origin, message_id: message.id, ordinal: message.ordinal }));
        return [...hits, ...(matches(conversation.title) ? [{ ...origin, message_id: null, ordinal: null }] : [])];
      }).slice(offset, offset + limit);
    },
    async saveMarkdown(markdown) {
      const url = URL.createObjectURL(new Blob([markdown], { type: 'text/markdown;charset=utf-8' }));
      const link = document.createElement('a');
      link.href = url;
      link.download = 'Boetos.md';
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      return true;
    },
    async messages(conversationId) {
      const bucket = conversations.find((item) => item.conversation.id === conversationId) ?? fail('not_found');
      return clone(bucket.messages);
    },
    async create(title) {
      if (!title.trim() || title.length > 200) fail('invalid_input');
      const conversation: Conversation = {
        id: crypto.randomUUID(), title: title.trim(), created_at: new Date().toISOString(), pinned: false, approval: 'semi_automatic', project_id: null,
      };
      conversations.unshift({ conversation, messages: [] });
      return clone(conversation);
    },
    async append(conversationId, content) {
      if (!content.trim() || content.length > MAX_CONTENT_BYTES) fail('invalid_input');
      return messageRoleAppend(conversationId, 'user', content.trim());
    },
    async remove(conversationId, deleteTasks) {
      const index = conversations.findIndex((item) => item.conversation.id === conversationId);
      if (index < 0) fail('not_found');
      const linked = [...attached].filter(([, id]) => id === conversationId).map(([taskId]) => taskId);
      if (deleteTasks) {
        for (const taskId of linked) {
          const task = tasks.find((item) => item.id === taskId);
          const attempt = task?.attempts[task.attempts.length - 1];
          if (attempt && !terminal(attempt.state)) return fail('busy');
        }
        for (const taskId of linked) {
          const task = tasks.find((item) => item.id === taskId);
          const attempt = task?.attempts[task.attempts.length - 1];
          attached.delete(taskId);
          if (!task || !attempt) continue;
          tasks.splice(tasks.indexOf(task), 1);
          const event: ActivityEvent = {
            seq: ++seq, schema_version: TASK_SCHEMA_VERSION, task_id: taskId, attempt_id: attempt.id,
            event_type: 'task_deleted', state: attempt.state, stage: attempt.stage,
            message_key: `task.${attempt.state}`, message_args: {}, created_at: new Date().toISOString(),
          };
          events.forEach((listener) => listener(clone(event)));
        }
      } else {
        for (const taskId of linked) attached.delete(taskId);
      }
      conversations.splice(index, 1);
    },
    async pin(conversationId, pinned) {
      const bucket = conversations.find((item) => item.conversation.id === conversationId) ?? fail('not_found');
      bucket.conversation.pinned = pinned;
      return clone(bucket.conversation);
    },
    async setProject(conversationId, projectId) {
      const bucket = conversations.find((item) => item.conversation.id === conversationId) ?? fail('not_found');
      bucket.conversation.project_id = projectId;
      return clone(bucket.conversation);
    },
    async approve(conversationId, level) {
      const bucket = conversations.find((item) => item.conversation.id === conversationId) ?? fail('not_found');
      bucket.conversation.approval = level;
      return clone(bucket.conversation);
    },
    async attach(conversationId, taskId) {
      if (!conversations.some((item) => item.conversation.id === conversationId)) fail('not_found');
      if (!tasks.some((task) => task.id === taskId)) fail('not_found');
      const already = attached.get(taskId) === conversationId;
      attached.set(taskId, conversationId);
      const task = tasks.find((item) => item.id === taskId)!;
      const attempt = task.attempts[task.attempts.length - 1];
      if (!already && attempt && terminal(attempt.state)) announce(taskId, attempt.id);
    },
    async watchMessages(onMessage) {
      messages.add(onMessage);
      return () => messages.delete(onMessage);
    },
  };

  return { tasks: taskApi, review, conversations: conversationApi };
}

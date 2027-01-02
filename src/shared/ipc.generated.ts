// Generado desde src-tauri/src/contract.rs. No editar.
import type { Workflow } from './workflow-ipc/Workflow';
import type { Issue } from './workflow-ipc/Issue';
import type { ComponentSummary } from './workflow-ipc/ComponentSummary';
import type { ComponentSpec } from './workflow-ipc/ComponentSpec';
import type { Risk } from './workflow-ipc/Risk';
import type { WorkflowVersionInfo } from './workflow-ipc/WorkflowVersionInfo';
import type { WorkflowRecord } from './workflow-ipc/WorkflowRecord';
import type { TriggerDef } from './workflow-ipc/TriggerDef';
import type { WorkflowSummary } from './workflow-ipc/WorkflowSummary';
import type { RunRecord } from './workflow-ipc/RunRecord';
import type { RunState } from './workflow-ipc/RunState';
import type { StepRecord } from './workflow-ipc/StepRecord';
import type { SchedulerConfig } from './workflow-ipc/SchedulerConfig';
import type { WorkflowTriggerView } from './workflow-ipc/WorkflowTriggerView';
export const WORKFLOW_CHANGED_EVENT = "workflow_changed";
export const REMOTE_CHANGED_EVENT = "remote_changed";
export const SCHEMA_VERSION = 1;
export const TASK_SCHEMA_VERSION = 1;
export const TASK_ACTIVITY_EVENT = "task_activity";
export const TASK_ACTIVITY_RESYNC = "task_activity_resync";
export const CONVERSATION_MESSAGE_EVENT = "conversation_message";
export type ChatProviderKind = "open_ai" | "gemini" | "ollama" | "anthropic" | "compatible" | "chat_gpt";
export type ChatConfig = { kind: ChatProviderKind,
/**
 * Vacío usa la URL por defecto de la familia.
 */
base_url: string, model: string, };
export type SavedKeyView = { kind: ChatProviderKind,
/**
 * Esquema, host y puerto del único destino que la recibe; `null` si hay que reescribirla.
 */
destination: string | null, };
export type ChatConfigView = { config: ChatConfig | null,
/**
 * La configuración vigente tiene una clave que se puede enviar a su dirección.
 */
credential_saved: boolean,
/**
 * Claves guardadas; cada una se usa solo con su familia y su destino.
 */
saved_keys: Array<SavedKeyView>, };
export type VoiceEngineView = { id: string, label: string, needs_credential: boolean, default_model: string, default_voice: string, };
export type VoiceSideConfig = { engine: string,
/**
 * Vacío usa el modelo predeterminado del motor.
 */
model: string,
/**
 * Vacío usa la voz predeterminada (solo síntesis).
 */
voice: string,
/**
 * Vacío usa la URL oficial.
 */
base_url: string,
/**
 * Ruta del programa del motor local (whisper-server de whisper.cpp); en model va
 * la ruta del modelo ggml-*.bin. Vacía en los motores de nube.
 */
executable: string, };
export type VoiceConfig = {
/**
 * Código de idioma de la voz (`es`, `en`).
 */
language: string, stt: VoiceSideConfig, tts: VoiceSideConfig,
/**
 * Dice en voz alta las respuestas del chat.
 */
speak_replies: boolean, };
export type VoiceConfigView = { config: VoiceConfig, stt_engines: Array<VoiceEngineView>, tts_engines: Array<VoiceEngineView>,
/**
 * Identificadores de motor con clave en el almacén del SO.
 */
credentials: Array<string>, };
export type VoiceSpeech = { "kind": "audio", mime: string, data: string, } | { "kind": "native" };
export type ChatModelView = { id: string, display_name: string | null, };
export type ChatFragment = { text: string,
/**
 * Solo si la respuesta falló: el motivo técnico, sin contenido de la conversación.
 */
detail?: string, };
export type SkillAction = { "action": "list" } | { "action": "install", name: string, instructions: string, } | { "action": "approve", id: string, } | { "action": "remove", id: string, } | { "action": "edit", id: string, instructions: string, } | { "action": "revert", id: string, version: number, } | { "action": "restore", id: string, };
export type RemoteAction = { "action": "get" } | { "action": "enable", enabled: boolean, } | { "action": "pair" } | { "action": "confirm", code: string, accept: boolean, } | { "action": "cancel_pairing" } | { "action": "forget", id: string, } | { "action": "reset_level", chat: string, };
export type RemoteView = { enabled: boolean,
/**
 * Encendido y con la red abierta.
 */
running: boolean, pairing: RemotePairingView, devices: Array<RemoteDeviceView>,
/**
 * Chats que conservan el nivel que les puso un celular, también uno ya olvidado.
 */
levels: Array<RemoteLevelView>, };
export type RemotePairingView = { "state": "idle" } | { "state": "offered", qr_svg: string, seconds_left: number, } | { "state": "confirm", name: string, code: string, };
export type RemoteDeviceView = { id: string, name: string,
/**
 * Segundos desde 1970.
 */
added_at: number, };
export type RemoteLevelView = { chat: string, title: string,
/**
 * Nombre del aparato cuando lo cambió; puede estar vacío.
 */
device: string, level: ApprovalLevel, };
export type ThemeEffectView = {
/**
 * `ring`, `burst`, `bubbles`, `glitch` o `fade`.
 */
kind: string, color: string, particles: number, duration_ms: number, };
export type ThemePaletteView = { base: string, surface: string, line: string, ink: string, muted: string, accent: string, accent_ink: string, bar: string | null, hover: string | null, active: string | null, raised: string | null, raised_hover: string | null, outline: string | null,
/**
 * Fondo de campos de formulario y selectores.
 */
field: string | null, };
export type ThemeEllipseView = { x: number, y: number, width: number, height: number, };
export type ThemeView = { id: string,
/**
 * Los integrados no se pueden borrar.
 */
builtin: boolean, name: { [key in string]: string }, greeting: { [key in string]: string }, palette: ThemePaletteView, appear: ThemeEffectView, vanish: ThemeEffectView,
/**
 * Multiplicador de frecuencia de los sonidos.
 */
pitch: number,
/**
 * Forma de onda o vacío para conservar la original.
 */
wave: string,
/**
 * Vacía: usar la silueta del robot integrado.
 */
silhouette: Array<ThemeEllipseView>,
/**
 * SVG validado; `None` en el personaje integrado, que dibuja el frontend.
 */
svg: string | null, };
export type ThemeWarningView = { id: string, reason: string, };
export type ThemeListView = { themes: Array<ThemeView>, default_id: string, warnings: Array<ThemeWarningView>, };
export type ThemeAction = { "action": "list" } | { "action": "set_default", id: string, } | { "action": "delete", id: string, } | { "action": "open_dir" } | { "action": "reload" };
export type MemoryView = { id: string,
/**
 * `preference`, `fact`, `person`, `project`, `decision`, `procedure` u `other`.
 */
category: string, title: string, content: string,
/**
 * `user` o `agent`.
 */
origin: string,
/**
 * Conversación de la que salió, si todavía existe en el historial.
 */
source_conversation_id: string | null, created_at: number,
/**
 * Segundos Unix de vencimiento; `null` es para siempre.
 */
expires_at: number | null, };
export type MemoryLinkView = { from_id: string, to_id: string, relation: string, };
export type MemoryBoard = { items: Array<MemoryView>, links: Array<MemoryLinkView>, };
export type MemoryAction = { "action": "list" } | { "action": "add", category: string, title: string, content: string, keep_days: number | null, } | { "action": "set_keep", id: string, keep_days: number | null, } | { "action": "remove", id: string, } | { "action": "link", from_id: string, to_id: string, relation: string, } | { "action": "unlink", from_id: string, to_id: string, relation: string, };
export type SkillView = { id: string, name: string, instructions: string,
/**
 * "user" o "agent".
 */
origin: string,
/**
 * Sin aprobar no se inyecta en ningún contexto.
 */
approved: boolean, archived: boolean,
/**
 * Textos anteriores, del más nuevo al más viejo.
 */
versions: Array<SkillVersionView>, };
export type AgentView = { id: string, name: string, role: string, system_prompt: string, model: string, max_steps: number, can_delegate: boolean,
/**
 * Perfil con el que corre; vacío, ninguno.
 */
profile_id: string, };
export type AgentInput = { id: string | null, name: string, system_prompt: string, model: string, max_steps: number, can_delegate: boolean, profile_id: string, };
export type RunView = { id: string, agent_id: string, agent_name: string, parent_run_id: string | null,
/**
 * chat|schedule|hook|delegate.
 */
source: string, goal: string, state: string, result: string | null, error: string | null, steps: number, created_at: number, started_at: number | null, finished_at: number | null,
/**
 * Proveedor y modelo; `null` si todavía no lo llamó o es anterior al registro.
 */
provider: string | null, model: string | null, input_tokens: number, output_tokens: number,
/**
 * Parte de los tokens se calculó porque el proveedor no los informó.
 */
tokens_estimated: boolean,
/**
 * Perfil y nivel (`low`|`medium`|`high`) con los que corrió; `null` sin perfil.
 */
profile_id: string | null, reasoning: string | null, };
export type LimitsView = {
/**
 * De 1 a 1440.
 */
max_minutes: number,
/**
 * Entrada más salida, de 10 000 a 100 000 000.
 */
max_tokens: number,
/**
 * De 7 a 3650; `null` conserva todo.
 */
keep_days: number | null, };
export type HistoryCountView = { tasks: number, runs: number, tool_calls: number, workflow_runs: number, reminders: number, };
export type ReminderView = { id: number, text: string,
/**
 * Cuándo sonaba o va a sonar, en segundos Unix.
 */
at: number,
/**
 * Su hora pasó sin que se pudiera avisar.
 */
lost: boolean, };
export type ComputerWindowView = { program: string, title: string, };
export type ComputerLogView = {
/**
 * Segundos Unix.
 */
at: number, program: string, what: string, result: string, };
export type ComputerView = {
/**
 * `false` fuera de Windows.
 */
supported: boolean, enabled: boolean, programs: Array<string>, open: Array<ComputerWindowView>, log: Array<ComputerLogView>, };
export type BrowserAction = { "action": "get" } | { "action": "set_enabled", enabled: boolean, } | { "action": "show" } | { "action": "forget", origin: string, };
export type BrowserLoginView = { origin: string, user: string, };
export type BrowserView = {
/**
 * `false` fuera de Windows.
 */
supported: boolean, enabled: boolean,
/**
 * Sitios con clave guardada; la clave no se puede volver a ver.
 */
logins: Array<BrowserLoginView>, };
export type ContactAction = { "action": "get" } | { "action": "invite", name: string, } | { "action": "join", name: string, invite: string, } | { "action": "confirm", code: string, accept: boolean, } | { "action": "cancel" } | { "action": "permit", id: string, messages: boolean, schedule: boolean, } | { "action": "send", id: string, text: string, options: Array<string>, } | { "action": "reply", id: string, request: string, choice: number | null, } | { "action": "remove", id: string, forget: boolean, };
export type ContactView = { id: string, name: string, linked: boolean, can_message: boolean, can_schedule: boolean, };
export type ContactMessageView = { contact: string, id: string, outgoing: boolean,
/**
 * Segundos Unix.
 */
at: number, text: string, options: Array<string>, reply_to: string | null, choice: number | null,
/**
 * `pending`, `delivered`, `received` o `refused`.
 */
delivery: string, reason: string, };
export type ContactsView = { name: string,
/**
 * `idle`, `invited`, `confirm`, `waiting` o `failed`.
 */
state: string, invite: string,
/**
 * Nombre de quien quiere vincularse, si se sabe.
 */
peer: string, code: string, contacts: Array<ContactView>, messages: Array<ContactMessageView>, };
export type ObservedView = {
/**
 * Segundos Unix.
 */
at: number, program: string, title: string, text: string, };
export type ObserveProposalView = { key: string,
/**
 * `sequence` o `request`.
 */
kind: string, steps: Array<string>, times: number, when: number[], };
export type ObserveView = {
/**
 * `false` fuera de Windows.
 */
supported: boolean, enabled: boolean, paused: boolean, screen_text: boolean, excluded: Array<string>,
/**
 * Lo último anotado, del más nuevo al más viejo.
 */
recorded: Array<ObservedView>,
/**
 * Cuántas anotaciones hay en total.
 */
total: number, proposals: Array<ObserveProposalView>, };
export type RunStepView = { ordinal: number, kind: string, text: string, created_at: number, };
export type TriggerView = { id: string, kind: string, name: string, agent_id: string, agent_name: string, prompt: string,
/**
 * Expresión cron del schedule (5 campos, o 6 con segundos primero; hora local).
 */
cron: string | null,
/**
 * Con qué nivel de aprobación corre.
 */
approval: ApprovalLevel, event: string | null, enabled: boolean, approved: boolean, origin: string, next_run_at: number | null, last_run_at: number | null,
/**
 * Hora Unix y motivo del último schedule omitido, si hubo uno.
 */
last_skip_at: number | null, last_skip_reason: string | null, };
export type CronPreview = {
/**
 * Se pudo leer (5 o 6 campos válidos).
 */
valid: boolean,
/**
 * Es válida pero dispara más seguido que cada 60 s, así que no se acepta.
 */
too_frequent: boolean,
/**
 * Los próximos disparos (segundos Unix, hora local de la máquina); hasta 3.
 */
next: Array<number>, };
export type ChatGptView = {
/**
 * Hay una sesión iniciada.
 */
connected: boolean,
/**
 * Se permitió usar el plan; sin esto no se envía ningún pedido.
 */
plan_enabled: boolean,
/**
 * Hay una cuenta registrada en este equipo, con o sin sesión.
 */
registered: boolean,
/**
 * Correo de esa cuenta.
 */
email: string | null,
/**
 * Falta avisar, por primera vez, que se usa el plan.
 */
show_welcome: boolean,
/**
 * El último cierre de sesión no se pudo confirmar en OpenAI.
 */
revocation_unconfirmed: boolean, };
export type ProjectView = { id: string, name: string, path: string, };
export type TriggerInput = { kind: string, name: string, agent_id: string | null, prompt: string,
/**
 * Expresión cron del schedule (5 campos, o 6 con segundos primero; hora local).
 */
cron: string | null,
/**
 * Con qué nivel de aprobación corre.
 */
approval: ApprovalLevel, event: string | null, };
export type OrchestraAction = { "action": "list" } | { "action": "save_agent", agent: AgentInput, } | { "action": "delete_agent", id: string, } | { "action": "create_trigger", trigger: TriggerInput, } | { "action": "set_trigger", id: string, enabled: boolean, approve: boolean, } | { "action": "delete_trigger", id: string, } | { "action": "start_run", agent_id: string, goal: string, } | { "action": "cancel_run", id: string, } | { "action": "add_project", name: string, path: string, } | { "action": "remove_project", id: string, } | { "action": "set_default_approval", level: ApprovalLevel, } | { "action": "set_trigger_approval", id: string, level: ApprovalLevel, } | { "action": "revoke_action_grant", key: string, };
export type ApprovalLevel = "manual" | "semi_automatic" | "automatic";
export type ActionGrantView = { key: string, label: string, };
export type OrchestraView = { agents: Array<AgentView>, triggers: Array<TriggerView>, runs: Array<RunView>, projects: Array<ProjectView>,
/**
 * Nivel de aprobación de los chats nuevos.
 */
default_approval: ApprovalLevel,
/**
 * Permisos «siempre» de acciones (los de herramientas MCP van aparte).
 */
grants: Array<ActionGrantView>,
/**
 * Chats con un comando de proyecto corriendo (`chat_cancel` lo detiene).
 */
commands: Array<string>, };
export type WorkflowAction = { "action": "list" } | { "action": "get", id: string, } | { "action": "save", definition: Workflow, confirm_widening: boolean, } | { "action": "version", id: string, version: number, } | { "action": "approve", id: string, version: number,
/**
 * La persona confirmó dar permiso «siempre» a las herramientas que faltan.
 */
grant_mcp?: boolean, } | { "action": "activate", id: string, } | { "action": "pause", id: string, } | { "action": "delete", id: string, } | { "action": "describe", id: string, } | { "action": "catalog" } | { "action": "templates" } | { "action": "search", query: string, category: string | null, } | { "action": "validate", definition: Workflow, };
export type WorkflowSummaryView = { triggers: Array<string>, reads: Array<string>, writes: Array<string>, sends: Array<string>, risk: Risk, cost: string, permissions: Array<string>, };
export type WorkflowProposalView = { definition: Workflow, summary: WorkflowSummaryView, };
export type WorkflowLatestRun = { state: RunState, started_at: number, };
export type WorkflowView = { "kind": "list", workflows: Array<WorkflowSummary>,
/**
 * Disparadores de la versión vigente, por id de workflow, para la lista.
 */
triggers: { [key in string]: Array<TriggerDef> }, last_runs: { [key in string]: WorkflowLatestRun }, } | { "kind": "definition", record: WorkflowRecord, } | { "kind": "detail", record: WorkflowRecord, issues: Array<Issue>, summary: WorkflowSummaryView, versions: Array<WorkflowVersionInfo>,
/**
 * Cambio que propuso el agente y espera en una tarjeta del chat; todavía no se guardó.
 */
proposed: WorkflowProposalView | null, } | { "kind": "catalog", components: Array<ComponentSpec>, } | { "kind": "issues", issues: Array<Issue>, } | { "kind": "hits", components: Array<ComponentSummary>, } | { "kind": "templates", templates: Array<Workflow>, } | { "kind": "version_definition", version: number, definition: Workflow, };
export type WorkflowRunInput = { workflow_id: string, inputs: JsonValue, dry_run: boolean, pinned: { [key in string]: JsonValue }, resume_from: string | null,
/**
 * «Ejecutar hasta aquí»: termina apenas corre este nodo.
 */
until: string | null, };
export type WorkflowStarted = { run_id: string, state: RunState, };
export type WorkflowRunsView = { "kind": "list", runs: Array<RunRecord>, } | { "kind": "detail", run: RunRecord, steps: Array<StepRecord>, };
export type WorkflowSchedulerView = { config: SchedulerConfig, triggers: Array<WorkflowTriggerView>, };
export type WorkflowPause = { workflow_id: string, workflow_name: string,
/**
 * El paso en espera: su `input` lleva la pregunta.
 */
step: StepRecord, };
export type WorkflowSchedulerInput = { config: SchedulerConfig, };
export type McpAction = { "action": "list" } | { "action": "register", name: string, version: string, command: string, args: Array<string>,
/**
 * Servidor remoto (https): si viene, `command` va vacío.
 */
url: string | null,
/**
 * Token Bearer del servidor remoto; va solo al almacén del SO, nunca vuelve a la UI.
 */
token: string | null,
/**
 * Aislamiento de uno local; `null` en remotos y en modo de confianza.
 */
sandbox: McpSandboxView | null, } | { "action": "isolate", id: string, sandbox: McpSandboxView | null, } | { "action": "discover", id: string, } | { "action": "enable", id: string, descriptor: string, enabled: boolean, } | { "action": "remove", id: string, };
export type McpFolderView = { path: string,
/**
 * También crear, modificar y borrar; si no, solo leer.
 */
write: boolean, };
export type McpSandboxView = { network: boolean, folders: Array<McpFolderView>, };
export type McpToolView = { name: string, description: string, schema: string, descriptor: string, enabled: boolean, };
export type McpServerView = { id: string, name: string, version: string, command: string, args: Array<string>,
/**
 * Dirección del servidor si es remoto.
 */
url: string | null,
/**
 * `null` en remotos y en locales en modo de confianza.
 */
sandbox: McpSandboxView | null, tools: Array<McpToolView>, };
export type McpAuditView = { id: string, profile_id: string, item_id: string, version: string, tool: string, state: string, approved: boolean, started_at: number, };
export type McpView = {
/**
 * Este sistema puede aislar un servidor local.
 */
isolation: boolean, servers: Array<McpServerView>, audit: Array<McpAuditView>, };
export type McpApproval = { token: string, profile_id: string, name: string, version: string, command: string, args: Array<string>, tool: string, arguments: string, };
export type McpResult = { text: string, is_error: boolean, };
export type ProposalResult = { ok: boolean, text: string, stopped: boolean, };
export type McpGrantAction = { "action": "list" } | { "action": "revoke", item_id: string, tool: string, skill: boolean, };
export type McpGrantView = { item_id: string, server: string,
/**
 * Nombre de la herramienta o uri de la skill.
 */
tool: string, skill: boolean,
/**
 * `false` si el servidor cambió la herramienta desde que se concedió: ya no rige. De una
 * skill no se sabe sin preguntarle al servidor: es siempre `true`.
 */
valid: boolean, };
export type DemoState = "idle" | "queued" | "running" | "cancelling" | "completed" | "failed" | "cancelled" | "interrupted";
export type DemoStage = "preparing_input" | "sending" | "streaming" | "verifying" | "repairing" | "planning" | "delegating" | "consolidating";
export type DemoActivity = { state: DemoState, stage: DemoStage | null, warnings?: boolean, };
export type ShellSnapshot = { schema_version: number, visible: boolean, activity: DemoActivity, };
export type WindowVisibility = { visible: boolean, };
export type AvatarPoint = { x: number, y: number, };
export type HitRegion = { x: number, y: number, width: number, height: number, };
export type GestureEvent = { grip: AvatarPoint, };
export type AvatarScaleEvent = {
/**
 * Porcentaje vigente: 25, 50, 75 o 100.
 */
percent: number,
/**
 * Lado de la ventana en px lógicos.
 */
size: number, };
export type GestureVelocity = { x: number, y: number, };
export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;
export type AttemptState = "queued" | "running" | "cancelling" | "completed" | "failed" | "cancelled" | "interrupted";
export type Stage = "preparing_input" | "sending" | "streaming" | "verifying" | "repairing" | "planning" | "delegating" | "consolidating";
export type ErrorCode = "auth_required" | "usage_limited" | "provider_timeout" | "provider_unavailable" | "context_exceeded" | "content_rejected" | "invalid_output" | "attempt_timeout";
export type EventType = "state_changed" | "stage_changed" | "task_deleted";
export type StartTaskInput = { objective: string,
/**
 * Execution-only data. Only its fingerprint goes into the task history.
 */
payload: JsonValue,
/**
 * Stable discriminant for retries. When present, `retry_task` accepts any payload as long
 * as the objective and this key match the original task; when absent, the whole input must
 * match. It is not serialized when absent, so existing request fingerprints stay valid.
 */
retry_key?: string, };
export type StartedTask = { task_id: string, attempt_id: string, };
export type TaskResult = { output_schema_version: number, summary: string, result: JsonValue, references: JsonValue, validation: JsonValue, omissions: JsonValue, };
export type AttemptMetadata = { provider_id: string | null, model: string | null, prompt_version: string | null, params: JsonValue | null, input_tokens: number | null, output_tokens: number | null,
/**
 * Milliseconds from the start of execution to the first provider text.
 */
first_token_ms: number | null,
/**
 * Milliseconds from the start of execution to the end of the attempt.
 */
duration_ms: number | null, };
export type Attempt = { id: string, number: number, state: AttemptState, stage: Stage | null, error_code: ErrorCode | null, result: TaskResult | null, metadata: AttemptMetadata, created_at: string, ended_at: string | null, };
export type Task = { id: string, objective: string, created_at: string,
/**
 * Ascending attempt number. The last attempt determines the task state.
 */
attempts: Array<Attempt>, };
export type TaskHistoryCursor = { created_at: string, id: string, };
export type ActivitySnapshot = { schema_version: number, cursor: number, tasks: Array<Task>, history_before?: TaskHistoryCursor, };
export type ActivityEvent = { seq: number, schema_version: number, task_id: string, attempt_id: string, event_type: EventType, state: AttemptState, stage: Stage | null, message_key: string, message_args: JsonValue, created_at: string, };
export type StreamChunk = { task_id: string, attempt_id: string, text: string, };
export type TaskIpcError = "request_conflict" | "busy" | "shutting_down" | "not_found" | "invalid_input" | "retry_input_mismatch" | "storage";
export type CredentialStatus = { saved: boolean, };
export type CredentialIpcError = "invalid_reference" | "invalid_secret" | "secret_too_long" | "unavailable";
export type OutputModeSetting = "json_schema" | "json_text";
export type LanguageSetting = "es" | "en";
export type FileChangeKind = "created" | "modified" | "deleted";
export type FileChangeView = { path: string, change: FileChangeKind, folder: boolean, unsaved: boolean, };
export type FileSetState = "applied" | "undoing" | "undone" | "redoing";
export type FileSetView = { id: string, state: FileSetState, command: boolean, files: Array<FileChangeView>, };
export type FileConflictMode = "ask" | "keep" | "overwrite";
export type FileRestoreView = { set: FileSetView, conflicts: Array<string>, failed: Array<string>, };
export type ShortcutAction = "panel" | "move" | "talk";
export type ShortcutSource = "default" | "custom" | "env";
export type ShortcutView = { action: ShortcutAction, accelerator: string, source: ShortcutSource, registered: boolean, };
export type AppSettings = {
/**
 * Identificador estable `[a-z0-9_-]`; también es la referencia de credencial.
 */
provider_id: string,
/**
 * URL completa (HTTPS, o HTTP solo en una dirección loopback literal).
 */
endpoint: string, model: string, context_window: number, output_mode: OutputModeSetting, max_completion_tokens: number, language: LanguageSetting, };
export type AppSettingsView = {
/**
 * `None` hasta que el usuario guarda una configuración.
 */
settings: AppSettings | null,
/**
 * Referencia con la que se guarda la clave (`provider_id`), si hay ajustes.
 */
credential_reference: string | null,
/**
 * Si el almacén del SO tiene una clave para esa referencia.
 */
credential_saved: boolean,
/**
 * Modelos certificados por `real-evals` en el catálogo local (`modelos.json`).
 * Solo estos pueden proponerse como predeterminados en la UI.
 */
evaluated_models: Array<CatalogEntryView>,
/**
 * Si el modelo configurado ahora está en el catálogo.
 */
model_evaluated: boolean, };
export type DestinationKind = "offline" | "local" | "remote";
export type DestinationView = { kind: DestinationKind, endpoint: string | null, };
export type ChangeKindView = "added" | "modified" | "deleted" | "renamed" | "copied";
export type OmissionReasonView = "binary" | "lockfile" | "generated" | "minified" | "vendored" | "hunk_truncated" | "over_budget";
export type ManifestFileView = {
/**
 * Id estable en el diff (`F1`, `F2`…); se repite si el archivo cruza grupos.
 */
id: string, path: string, change: ChangeKindView, added_lines: number, removed_lines: number,
/**
 * Algún fragmento del archivo se recortó para entrar en el presupuesto.
 */
truncated: boolean,
/**
 * Ruta anterior en renombres y copias.
 */
from_path: string | null, };
export type ReviewGroupView = { index: number, estimated_tokens: number, files: Array<ManifestFileView>, };
export type OmissionView = { path: string, reason: OmissionReasonView,
/**
 * Id de fragmento afectado (`F1:H2`); `None` si se omitió el archivo entero.
 */
reference: string | null, };
export type ReviewPlanView = { plan_id: string,
/**
 * Segundos que el plan sigue vigente en RAM desde su preparación.
 */
expires_in_secs: number, provider: string, model: string, prompt_version: string, destination: DestinationView, context_window: number, groups: Array<ReviewGroupView>, omissions: Array<OmissionView>,
/**
 * Estimación conservadora de tokens de entrada (suma de los grupos).
 */
estimated_tokens: number,
/**
 * Entrada lista para `start_task` o `retry_task`; el panel la pasa sin tocarla.
 */
task_input: StartTaskInput, };
export type ReviewIpcError = "invalid_patch" | "invalid_objective" | "invalid_settings" | "settings_incomplete" | "auth_required" | "context_exceeded" | "plans_full" | "too_many_groups" | "internal";
export type Conversation = { id: string, title: string, created_at: string,
/**
 * Fijada por la persona: el listado la muestra antes que las demás.
 */
pinned: boolean,
/**
 * Cuándo pide permiso el agente en este chat.
 */
approval: ApprovalLevel,
/**
 * Proyecto al que pertenece: el agente trabaja en su carpeta.
 */
project_id: string | null, };
export type MessageRole = "user" | "assistant" | "system";
export type MessageStatus = "complete" | "stopped" | "failed";
export type Message = { id: string, conversation_id: string,
/**
 * Starts at 1 and grows by one within a conversation.
 */
ordinal: number, role: MessageRole, content: string, created_at: string | null, status: MessageStatus, reply_to: string | null, error_code: string | null, };
export type ConversationIpcError = "invalid_input" | "not_found" | "busy" | "storage";
export type ChatMemoryView = { excluded: boolean, summary: string | null, };
export type GoalView = { text: string, conditions: string, command: string, checker: string, max_turns: number, max_minutes: number, max_tokens: number,
/**
 * `active`, `paused`, `met`, `stopped` o `cancelled`.
 */
state: string, turns: number, seconds: number, tokens: number, note: string, };
export type BriefingSettings = { enabled: boolean,
/**
 * `HH:MM` en la hora local de la PC.
 */
time: string,
/**
 * De lunes a domingo.
 */
days: [boolean, boolean, boolean, boolean, boolean, boolean, boolean], reminders: boolean, chats: boolean, projects: boolean, automations: boolean,
/**
 * Tope de tokens de cada resumen.
 */
max_tokens: number, };
export type BriefingPreference = { topic: string, liked: boolean, };
export type BriefingRequest = { "op": "get" } | { "op": "save", settings: BriefingSettings, } | { "op": "react", topic: string, liked: boolean, } | { "op": "forget", topic: string, } | { "op": "run" };
export type BriefingView = { settings: BriefingSettings, preferences: Array<BriefingPreference>,
/**
 * Tokens del último resumen.
 */
tokens: number, };
export type SkillVersionView = { version: number, instructions: string, };
export type LessonSettings = {
/**
 * Repasar los chats quietos sin que se lo pidan.
 */
review: boolean,
/**
 * Aprender sin pedir aprobación.
 */
auto_approve: boolean,
/**
 * Tope diario del repaso.
 */
daily_tokens: number, };
export type LessonRequest = { "op": "get" } | { "op": "save", settings: LessonSettings, } | { "op": "learn", conversation_id: string, } | { "op": "approve", skill: string, } | { "op": "undo", skill: string, previous: number | null, };
export type LessonView = { settings: LessonSettings,
/**
 * Tras `learn`: `saved`, `nothing`, `external` o `failed`.
 */
result: string | null, };
export type ConversationMatch = { conversation_id: string, title: string, message_id: string | null, ordinal: number | null, };
export type FeedbackIpcError = "invalid_input" | "not_found" | "storage";
export type CatalogMetricsView = { cases: number, schema_conformance: number | null, invented_confirmed_references: number, repair_rate: number | null, expected_file_coverage: number | null, required_topics_literal: number | null, forbidden_claims_found: number, language_match: number | null, judge_mean: number | null, judge_min: number | null, };
export type CatalogEntryView = { provider_id: string, model: string, context_window: number, output_mode: OutputModeSetting, prompt_version: string, max_completion_tokens: number,
/**
 * Fin del run que calificó, segundos desde el epoch Unix.
 */
evaluated_at: number, metrics: CatalogMetricsView, };
export type ReasoningLevelView = "low" | "medium" | "high";
export type ProfileKindView = "predefined" | "permanent" | "temporary";
export type CatalogKindView = "mcp_server" | "skill";
export type ProfileView = {
/**
 * Estable y reutilizable tras la baja: una reutilización nunca hereda
 * asignaciones anteriores.
 */
id: string, name: string, kind: ProfileKindView, provider_id: string, model: string, reasoning: ReasoningLevelView,
/**
 * Prompt propio; presente solo en los temporales.
 */
prompt?: string,
/**
 * Vencimiento en segundos Unix; presente solo en los temporales.
 */
expires_at?: number, };
export type ProfileInput = {
/**
 * `[a-z0-9_-]` (1..=100), sin empezar con `predefined-`; no puede cambiar
 * al actualizar (es la identidad del perfil).
 */
id: string,
/**
 * 1..=200 caracteres tras recortar espacios; se guarda recortado.
 */
name: string,
/**
 * Solo `Permanent` o `Temporary`; `Predefined` se rechaza.
 */
kind: ProfileKindView, provider_id: string, model: string, reasoning: ReasoningLevelView,
/**
 * Obligatorio no vacío en temporales; debe ser nulo en permanentes.
 */
prompt?: string,
/**
 * Segundos Unix, estrictamente futuro en temporales; nulo en permanentes.
 */
expires_at?: number, };
export type ProfileModelOptionView = { provider_id: string, model: string, reasoning: Array<ReasoningLevelView>, };
export type ProfilesView = { profiles: Array<ProfileView>, options: Array<ProfileModelOptionView>, };
export type CatalogItemView = { id: string, name: string, kind: CatalogKindView,
/**
 * Versión declarada del ítem (p. ej. `1.2.0`).
 */
version: string,
/**
 * Si el ítem declara ser de solo lectura (relevante para el modo automático).
 */
read_only: boolean, };
export type RevokedItemView = { revoked: boolean, };
export type RevokedItemsView = { revoked: number, };
export type ProfileIpcError = "request_conflict" | "not_found" | "invalid_input" | "storage";
export type ExportFileInfo = {
/**
 * Nombre dentro del directorio elegido (`diff.patch`, `expected.json`, `respuesta.json`).
 */
name: string,
/**
 * Tamaño en bytes del contenido completo.
 */
size: number,
/**
 * Primeros caracteres del contenido, para revisar antes de confirmar.
 */
preview: string, };
export type ExportCaseIpcError = "not_found" | "no_confirmed_result" | "conflict" | "internal";
export type ReviewLanguage = "es" | "en";
export type ReviewChange = { title: string, detail: string, refs: Array<string>, };
export type ReviewRisk = { detail: string, refs: Array<string>, };
export type ReviewOutputBody = { language: ReviewLanguage, summary: string, changes: Array<ReviewChange>, risks: Array<ReviewRisk>, };
export type ReviewGroupsBody = { groups: Array<ReviewOutputBody>, consolidation_over_budget: boolean, };
export type ReviewEmptyBody = { summary: string, };
export type ReviewResultBody = ReviewOutputBody | ReviewGroupsBody | ReviewEmptyBody;
export type ReviewChangeKind = "added" | "modified" | "deleted" | "renamed" | "copied";
export type ReviewLineRange = { start: number, end: number, };
export type ReviewReference = { id: string, kind: ReviewChangeKind, path: string, old_path: string | null, new_path: string | null, old_lines: ReviewLineRange | null, new_lines: ReviewLineRange | null, truncated: boolean, };
export type ReviewValidationIssue = { "kind": "schema", message: string, } | { "kind": "empty_text", field: string, } | { "kind": "missing_references", field: string, } | { "kind": "unknown_reference", field: string, id: string, } | { "kind": "declared_language", expected: ReviewLanguage, actual: ReviewLanguage, } | { "kind": "detected_language", field: string, expected: ReviewLanguage, detected: string | null, };
export type ReviewValidationWarning = { "kind": "discarded_reference", field: string, id: string, } | { "kind": "uncited_files", paths: Array<string>, } | { "kind": "text_too_long", actual: number, limit: number, };
export type ReviewValidationReport = { repair_used: boolean, initial_issues: Array<ReviewValidationIssue>, warnings: Array<ReviewValidationWarning>, };
export type ReviewCallKind = { "kind": "group", index: number, repair: boolean, } | { "kind": "consolidation", repair: boolean, };
export type ReviewTokenUsage = { input_tokens: number, output_tokens: number, };
export type ReviewCallMetrics = { call: ReviewCallKind, usage: ReviewTokenUsage | null, first_token_ms: number | null, duration_ms: number | null, };
export type ReviewSubtask = { task_id: string, attempt_id: string, index: number, allowed_refs: Array<string>, cited_refs: Array<string>, summary: string, };
export type ReviewValidation = {
/**
 * Ausente en resultados históricos o revisiones directas.
 */
subtasks?: Array<ReviewSubtask>, repair_used: boolean, groups: Array<ReviewValidationReport>, consolidation: ReviewValidationReport | null, consolidation_over_budget: boolean, calls: Array<ReviewCallMetrics>, };
export type ReviewOmissionReason = "binary" | "lockfile" | "generated" | "minified" | "vendored" | "hunk_truncated" | "over_budget";
export type ReviewOmission = { path: string, reason: ReviewOmissionReason, reference: string | null, };

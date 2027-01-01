//! Contrato IPC del prototipo visual. Los DTO se exportan a TypeScript con ts-rs.
//!
//! `get_shell_snapshot()` → ShellSnapshot (ambas ventanas).
//! `set_demo_activity({ activity })` → void (panel).
//! `hide_panel()` → void (panel).
//! `set_avatar_hit_mask({ regions })` → void (avatar).
//! `begin_gesture({ grip, velocity })` → void (avatar; `velocity` es un Channel).
//! `show_avatar_menu()` → void (avatar).
//! Panel de tareas: `start_task({ requestId, input })` → StartedTask,
//! `retry_task({ taskId, input })` → StartedTask,
//! `cancel_task({ taskId })` → AttemptState, `get_task({ taskId })` → Task | null,
//! `get_activity({ before? })` → ActivitySnapshot, `subscribe_stream({ stream })` → number,
//! `unsubscribe_stream({ subscriptionId })` → void.
//! Suscribirse a `task_activity` (ActivityEvent) y `task_activity_resync` (void)
//! antes del snapshot. Al detectar un salto de secuencia, pedir otro snapshot.
//! Los fragmentos de `stream` son efímeros y llevan su ID de tarea e intento.
//! Credenciales (solo panel): `credential_status({ reference })` → CredentialStatus,
//! `save_credential({ reference, secret })` → void, `delete_credential({ reference })` → void.
//! Errores: CredentialIpcError. El secreto solo viaja panel → host.
//! Revisión (solo panel): `get_settings()` → AppSettingsView,
//! `set_settings({ settings })` → AppSettingsView,
//! `prepare_review({ patch, objective? })` → ReviewPlanView,
//! `discard_review_plan({ planId })` → void. Errores: ReviewIpcError.
//! `ReviewPlanView.task_input` se pasa tal cual a `start_task`/`retry_task`
//! (lleva `retry_key`: el mismo diff admite `retry_task` con un plan nuevo).
//! Conversaciones (solo panel): `list_conversations()` → Conversation[] (nuevas primero),
//! `get_messages({ conversationId })` → Message[], `create_conversation({ title })` →
//! Conversation, `append_message({ conversationId, content })` → Message (rol `user`),
//! `delete_conversation({ conversationId, deleteTasks })` → void,
//! `attach_task({ conversationId, taskId })` → void,
//! `rename_conversation({ conversationId, title })` → Conversation,
//! `search_conversations({ query, offset, limit })` → ConversationMatch[],
//! `get_chat_memory({ conversationId })` → ChatMemoryView;
//! `set_chat_memory_excluded({ conversationId, excluded })` → ();
//! `chat_embedding_enabled()` → boolean; `set_chat_embedding({ enabled })` → ().
//! `save_conversation_markdown({ markdown, dialogTitle })` → bool (`false` si cancela).
//! Errores: ConversationIpcError.
//! Al terminar una tarea adherida, el host agrega un mensaje `assistant` (resultado o error
//! clasificado) y emite `conversation_message` (Message) al panel.
//! `chat_reply({ conversationId, fragments })` y `chat_repeat({ conversationId, previousId,
//! confirmEffects, fragments })` → Message guardado, completo o parcial. `chat_repeat` reutiliza
//! la pregunta. Si hubo posibles efectos exige confirmación y responde sin herramientas.
//! Atajos (solo panel): `get_shortcuts()` → ShortcutView[],
//! `set_shortcut({ action, accelerator? })` → ShortcutView[] (sin `accelerator` vuelve al de
//! fábrica; vacío lo deja sin asignar; errores `env`, `invalid`, `duplicate`, `busy`,
//! `storage`, `forbidden`) y `capture_shortcut({ active })` → void.
//! Archivos cambiados por el agente (solo panel): `get_file_changes({ setId })` → FileSetView,
//! `get_file_change_diff({ setId, path })` → string | null y
//! `restore_file_changes({ setId, redo, mode })` → FileRestoreView (errores `not_found`,
//! `storage`, `busy`, `unavailable`, `forbidden`).
//! Valoraciones (solo panel): `save_feedback({ taskId, attemptId, rating, reason? })` →
//! Feedback, `get_feedback({ taskId })` → Feedback[] (una por intento; guardar de nuevo
//! reemplaza). Errores: FeedbackIpcError. Los tipos Feedback/FeedbackRating/NewFeedback
//! están en `src/shared/task-ipc`.
//! Catálogo de modelos evaluados (solo panel): el host lee `modelos.json` del directorio
//! de datos y lo expone en `AppSettingsView.evaluated_models` + `model_evaluated`.
//! Un modelo sin certificación se puede configurar a mano, pero nunca se propone
//! como predeterminado.
//! Exportar un caso (solo panel, QUAL-06): `preview_export_case({ patch, taskId })` →
//! ExportFileInfo[] (qué se copiaría, con avance recortado) y
//! `export_case({ patch, taskId, directory, confirmed })` → ExportFileInfo[]. Escribe
//! `diff.patch`, `expected.json` (omisiones y referencias verificables) y `respuesta.json`
//! (la respuesta confirmada como grabación) sólo con `confirmed: true`, sólo en el
//! directorio indicado, sin sobrescribir y sin enviar nada a ningún servicio.
//! Errores: ExportCaseIpcError.
//! Perfiles y catálogo MCP/skills (solo panel): `list_profiles()` → ProfilesView
//! (perfiles vigentes: los predefinidos derivados primero, luego los persistentes,
//! con las opciones provider/model/reasoning admisibles del catálogo evaluado),
//! `create_profile({ profile })` → ProfileView,
//! `update_profile({ id, profile })` → ProfileView,
//! `delete_profile({ id })` → void,
//! `list_catalog()` → CatalogItemView[] (por id),
//! `effective_catalog_items({ profileId })` → CatalogItemView[] (por id),
//! `assign_catalog_item({ profileId, itemId })` → void (idempotente; exige un
//! titular real y vigente: un predefinido conocido o un perfil guardado no
//! vencido), `revoke_catalog_item({ profileId, itemId })` → RevokedItemView,
//! `revoke_catalog_item_everywhere({ itemId })` → RevokedItemsView.
//! Errores: ProfileIpcError. Los perfiles se validan en el host contra el
//! catálogo evaluado (`modelos.json`): solo se admiten pares provider+model
//! evaluados y niveles de razonamiento que el catálogo declare. Los
//! predefinidos solo existen mientras el catálogo esté disponible: sin él no
//! se derivan y sus ids no reciben asignaciones. El tiempo lo mide siempre el
//! reloj del host; la UI nunca aporta vencimientos vigentes. La baja y la
//! revocación siguen disponibles aunque el modelo del perfil se retire.
//! Ningún comando de este grupo acepta ni devuelve secretos: las claves viven
//! en el almacén del SO y siguen sin cruzar hacia la UI.
//! MCP local (solo panel): `mcp_manage({ request })` → McpView,
//! `mcp_run({ profileId, itemId, tool, arguments, preview })` → McpResult.
//! El canal `preview` recibe McpApproval. `mcp_respond({ token, approve })`
//! consume la decisión; después de aprobar solo admite cancelar. La configuración
//! de inicio se almacena en claro y debe estar libre de credenciales.
//! Agente (solo panel): `proposal_resolve({ conversationId, id, decision, secrets, assign })` → ProposalResult
//! (decide una propuesta: ajuste sensible, servidor MCP o permiso de herramienta),
//! `set_conversation_project({ conversationId, projectId })`  Conversation
//! `set_conversation_approval({ conversationId, level })` → Conversation,
//! `setting_undo({ changeId })` → ProposalResult, `mcp_grants({ request })` → McpGrantView[],
//! `ui_settings_get()` → objeto, `ui_settings_set({ patch })` → objeto. Eventos al panel:
//! `agent_setting` ({ id, value }) y `agent_open_settings` ({ tab }). Los secretos de una
//! propuesta viajan solo panel → host y van al almacén del SO.
//! Eventos dirigidos: `window_visibility` (WindowVisibility),
//! `demo_activity` (DemoActivity), `avatar_scale` (AvatarScaleEvent) y
//! `gesture_click`, `gesture_drag_started`,
//! `gesture_hang_started`, `gesture_released`, `gesture_cancelled` (GestureEvent).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use boetos_tasks::ApprovalLevel;

pub const SCHEMA_VERSION: u32 = 1;
pub const AVATAR_LABEL: &str = "avatar";
pub const PANEL_LABEL: &str = "panel";
/// Ventana de workflows: lista, lienzo y trazas (TK #57).
pub const WORKFLOWS_LABEL: &str = "workflows";
pub const DEMO_ACTIVITY_EVENT: &str = "demo_activity";
pub const WINDOW_VISIBILITY_EVENT: &str = "window_visibility";
pub const TASK_ACTIVITY_EVENT: &str = "task_activity";
pub const TASK_ACTIVITY_RESYNC: &str = "task_activity_resync";
pub const CONVERSATION_MESSAGE_EVENT: &str = "conversation_message";
/// Cambió el acceso desde el celular: el panel vuelve a pedirlo.
pub const REMOTE_CHANGED_EVENT: &str = "remote_changed";
pub const AVATAR_SCALE_EVENT: &str = "avatar_scale";
pub const GESTURE_CLICK: &str = "gesture_click";
pub const GESTURE_DRAG_STARTED: &str = "gesture_drag_started";
pub const GESTURE_HANG_STARTED: &str = "gesture_hang_started";
pub const GESTURE_RELEASED: &str = "gesture_released";
pub const GESTURE_CANCELLED: &str = "gesture_cancelled";
/// El agente cambió un ajuste; el panel lo refleja. Carga `{ id, value }`.
pub const AGENT_SETTING_EVENT: &str = "agent_setting";
/// El agente pide abrir una pestaña de Ajustes. Carga `{ tab }`.
pub const AGENT_OPEN_SETTINGS_EVENT: &str = "agent_open_settings";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DemoState {
    #[default]
    Idle,
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DemoStage {
    PreparingInput,
    Sending,
    Streaming,
    Verifying,
    Repairing,
    /// El Coordinador prepara el plan de delegación localmente, sin llamar al proveedor.
    Planning,
    /// Las subtareas se envían a los agentes delegados a través del proveedor.
    Delegating,
    /// El Coordinador consolida los resultados de los subagentes con una llamada al proveedor.
    Consolidating,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, TS)]
pub struct DemoActivity {
    pub state: DemoState,
    pub stage: Option<DemoStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub warnings: Option<bool>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ShellSnapshot {
    pub schema_version: u32,
    pub visible: bool,
    pub activity: DemoActivity,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WindowVisibility {
    pub visible: bool,
}

/// Coordenadas CSS desde la esquina superior izquierda de la ventana avatar.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, TS)]
pub struct AvatarPoint {
    pub x: f64,
    pub y: f64,
}

/// Elipse del cuerpo, excluyendo brillos, sombras y partículas.
#[derive(Debug, Clone, Copy, Deserialize, TS)]
pub struct HitRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
pub struct GestureEvent {
    pub grip: AvatarPoint,
}

/// Tamaño del avatar elegido en la bandeja; la interfaz escala el arte completo
/// a `size` px lógicos (base 256) sin recortar nada.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
pub struct AvatarScaleEvent {
    /// Porcentaje vigente: 25, 50, 75 o 100.
    pub percent: u32,
    /// Lado de la ventana en px lógicos.
    pub size: f64,
}

/// Píxeles lógicos por segundo.
#[derive(Debug, Clone, Copy, Serialize, TS)]
pub struct GestureVelocity {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskIpcError {
    RequestConflict,
    Busy,
    ShuttingDown,
    NotFound,
    InvalidInput,
    RetryInputMismatch,
    Storage,
}

/// Estado de una credencial en el almacén del SO. El secreto nunca cruza hacia la UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
pub struct CredentialStatus {
    pub saved: bool,
}

/// Familia de API del proveedor de conversación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChatProviderKind {
    OpenAi,
    Gemini,
    Ollama,
    Anthropic,
    Compatible,
    /// La cuenta de ChatGPT: sin URL ni clave (ver `ChatGptView`).
    ChatGpt,
}

/// Proveedor de conversación elegido. La clave vive en el almacén del SO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChatConfig {
    pub kind: ChatProviderKind,
    /// Vacío usa la URL por defecto de la familia.
    pub base_url: String,
    pub model: String,
}

/// Una clave guardada: de qué familia es y adónde se puede enviar. Nunca lleva el valor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SavedKeyView {
    pub kind: ChatProviderKind,
    /// Esquema, host y puerto del único destino que la recibe; `null` si hay que reescribirla.
    pub destination: Option<String>,
}

/// Configuración vigente y qué familias tienen clave guardada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChatConfigView {
    pub config: Option<ChatConfig>,
    /// La configuración vigente tiene una clave que se puede enviar a su dirección.
    pub credential_saved: bool,
    /// Claves guardadas; cada una se usa solo con su familia y su destino.
    pub saved_keys: Vec<SavedKeyView>,
}

/// Motor de voz que se puede elegir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct VoiceEngineView {
    pub id: String,
    pub label: String,
    pub needs_credential: bool,
    pub default_model: String,
    pub default_voice: String,
}

/// Motor elegido para una de las dos direcciones (reconocer o sintetizar).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VoiceSideConfig {
    pub engine: String,
    /// Vacío usa el modelo predeterminado del motor.
    pub model: String,
    /// Vacío usa la voz predeterminada (solo síntesis).
    pub voice: String,
    /// Vacío usa la URL oficial.
    pub base_url: String,
    /// Ruta del programa del motor local (whisper-server de whisper.cpp); en model va
    /// la ruta del modelo ggml-*.bin. Vacía en los motores de nube.
    #[serde(default)]
    pub executable: String,
}

/// Configuración de voz; no contiene secretos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VoiceConfig {
    /// Código de idioma de la voz (`es`, `en`).
    pub language: String,
    pub stt: VoiceSideConfig,
    pub tts: VoiceSideConfig,
    /// Dice en voz alta las respuestas del chat.
    pub speak_replies: bool,
}

/// Configuración vigente, motores disponibles y qué motores tienen clave guardada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct VoiceConfigView {
    pub config: VoiceConfig,
    pub stt_engines: Vec<VoiceEngineView>,
    pub tts_engines: Vec<VoiceEngineView>,
    /// Identificadores de motor con clave en el almacén del SO.
    pub credentials: Vec<String>,
}

/// Resultado de sintetizar: audio para reproducir o dicho ya por el sistema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceSpeech {
    Audio { mime: String, data: String },
    Native,
}
/// Modelo ofrecido por el proveedor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChatModelView {
    pub id: String,
    pub display_name: Option<String>,
}

/// Trozo de respuesta en curso; es efímero y no se persiste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChatFragment {
    pub text: String,
    /// Solo si la respuesta falló: el motivo técnico, sin contenido de la conversación.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CredentialIpcError {
    InvalidReference,
    InvalidSecret,
    SecretTooLong,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OutputModeSetting {
    JsonSchema,
    JsonText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSetting {
    Es,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Created,
    Modified,
    Deleted,
}

/// Un archivo o carpeta que el agente cambió. `unsaved`: no hay copia para recuperarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FileChangeView {
    pub path: String,
    pub change: FileChangeKind,
    pub folder: bool,
    pub unsaved: bool,
}

/// `undoing` y `redoing`: se cortó a mitad y se puede completar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FileSetState {
    Applied,
    Undoing,
    Undone,
    Redoing,
}

/// Los cambios de una respuesta. `command`: hubo comandos, con posibles efectos fuera de la
/// carpeta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FileSetView {
    pub id: String,
    pub state: FileSetState,
    pub command: bool,
    pub files: Vec<FileChangeView>,
}

/// Qué hacer con lo que la persona cambió después del agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FileConflictMode {
    Ask,
    Keep,
    Overwrite,
}

/// Con `ask` y `conflicts` no vacío no se cambió nada. `failed`: lo que no se pudo restaurar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FileRestoreView {
    pub set: FileSetView,
    pub conflicts: Vec<String>,
    pub failed: Vec<String>,
}

/// Acción con atajo global.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    Panel,
    Move,
    Talk,
}

/// De dónde sale el atajo que rige: fábrica, la persona o una variable de entorno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutSource {
    Default,
    Custom,
    Env,
}

/// Un atajo como lo ve Ajustes. `accelerator` vacío es «sin asignar»; `registered` dice si el
/// sistema lo dio (uno sin asignar no está registrado).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ShortcutView {
    pub action: ShortcutAction,
    pub accelerator: String,
    pub source: ShortcutSource,
    pub registered: bool,
}

/// Ajustes no secretos del proveedor y del idioma de salida. La clave de API
/// vive en el almacén del SO bajo `provider_id` y nunca forma parte de esto.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
pub struct AppSettings {
    /// Identificador estable `[a-z0-9_-]`; también es la referencia de credencial.
    pub provider_id: String,
    /// URL completa (HTTPS, o HTTP solo en una dirección loopback literal).
    pub endpoint: String,
    pub model: String,
    pub context_window: u32,
    pub output_mode: OutputModeSetting,
    pub max_completion_tokens: u32,
    pub language: LanguageSetting,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct AppSettingsView {
    /// `None` hasta que el usuario guarda una configuración.
    pub settings: Option<AppSettings>,
    /// Referencia con la que se guarda la clave (`provider_id`), si hay ajustes.
    pub credential_reference: Option<String>,
    /// Si el almacén del SO tiene una clave para esa referencia.
    pub credential_saved: bool,
    /// Modelos certificados por `real-evals` en el catálogo local (`modelos.json`).
    /// Solo estos pueden proponerse como predeterminados en la UI.
    pub evaluated_models: Vec<CatalogEntryView>,
    /// Si el modelo configurado ahora está en el catálogo.
    pub model_evaluated: bool,
}

/// Resumen de métricas con el que un run calificó al modelo (QUALITY_AND_EVALS §6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
pub struct CatalogMetricsView {
    pub cases: u32,
    pub schema_conformance: Option<f64>,
    pub invented_confirmed_references: u32,
    pub repair_rate: Option<f64>,
    pub expected_file_coverage: Option<f64>,
    pub required_topics_literal: Option<f64>,
    pub forbidden_claims_found: u32,
    pub language_match: Option<f64>,
    pub judge_mean: Option<f64>,
    pub judge_min: Option<u8>,
}

/// Un modelo evaluado, seguro para ofrecer como predeterminado (MODEL-01).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct CatalogEntryView {
    pub provider_id: String,
    pub model: String,
    pub context_window: u32,
    pub output_mode: OutputModeSetting,
    pub prompt_version: String,
    pub max_completion_tokens: u32,
    /// Fin del run que calificó, segundos desde el epoch Unix.
    #[ts(type = "number")]
    pub evaluated_at: u64,
    pub metrics: CatalogMetricsView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Offline,
    Local,
    Remote,
}

/// Destino exacto de los datos. `endpoint` es `None` solo sin red.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct DestinationView {
    pub kind: DestinationKind,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKindView {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OmissionReasonView {
    Binary,
    Lockfile,
    Generated,
    Minified,
    Vendored,
    HunkTruncated,
    OverBudget,
}

/// Una línea del manifiesto que se enviará al proveedor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ManifestFileView {
    /// Id estable en el diff (`F1`, `F2`…); se repite si el archivo cruza grupos.
    pub id: String,
    pub path: String,
    pub change: ChangeKindView,
    pub added_lines: u32,
    pub removed_lines: u32,
    /// Algún fragmento del archivo se recortó para entrar en el presupuesto.
    pub truncated: bool,
    /// Ruta anterior en renombres y copias.
    pub from_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReviewGroupView {
    pub index: u32,
    pub estimated_tokens: u32,
    pub files: Vec<ManifestFileView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OmissionView {
    pub path: String,
    pub reason: OmissionReasonView,
    /// Id de fragmento afectado (`F1:H2`); `None` si se omitió el archivo entero.
    pub reference: Option<String>,
}

/// Vista de privacidad de una revisión preparada. Preparar no usa la red.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReviewPlanView {
    pub plan_id: String,
    /// Segundos que el plan sigue vigente en RAM desde su preparación.
    pub expires_in_secs: u32,
    pub provider: String,
    pub model: String,
    pub prompt_version: String,
    pub destination: DestinationView,
    pub context_window: u32,
    pub groups: Vec<ReviewGroupView>,
    pub omissions: Vec<OmissionView>,
    /// Estimación conservadora de tokens de entrada (suma de los grupos).
    pub estimated_tokens: u32,
    /// Entrada lista para `start_task` o `retry_task`; el panel la pasa sin tocarla.
    pub task_input: boetos_tasks::StartTaskInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConversationIpcError {
    /// Título, contenido o ids en blanco o fuera de límites.
    InvalidInput,
    /// La conversación o la tarea no existe.
    NotFound,
    /// Borrar con tareas incluidas mientras alguna sigue activa; hay que detenerla antes.
    Busy,
    Storage,
}

/// Lo que la persona fija.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct BriefingSettings {
    pub enabled: bool,
    /// `HH:MM` en la hora local de la PC.
    pub time: String,
    /// De lunes a domingo.
    pub days: [bool; 7],
    pub reminders: bool,
    pub chats: bool,
    pub projects: bool,
    pub automations: bool,
    /// Tope de tokens de cada resumen.
    pub max_tokens: u32,
}

impl Default for BriefingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            time: "08:00".into(),
            days: [true; 7],
            reminders: true,
            chats: true,
            projects: true,
            automations: true,
            max_tokens: 20_000,
        }
    }
}

/// Una reacción guardada: qué temas sirven y cuáles no.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BriefingPreference {
    pub topic: String,
    pub liked: bool,
}

/// Pedido del panel sobre el resumen de la mañana.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BriefingRequest {
    Get,
    Save { settings: BriefingSettings },
    React { topic: String, liked: bool },
    Forget { topic: String },
    Run,
}

/// Cómo está el resumen de la mañana.
#[derive(Debug, Clone, Serialize, TS)]
pub struct BriefingView {
    pub settings: BriefingSettings,
    pub preferences: Vec<BriefingPreference>,
    /// Tokens del último resumen.
    #[ts(type = "number")]
    pub tokens: u64,
}

/// El objetivo de un chat como lo ve el panel.
#[derive(Debug, Clone, Serialize, TS)]
pub struct GoalView {
    pub text: String,
    pub conditions: String,
    pub command: String,
    pub checker: String,
    pub max_turns: u32,
    pub max_minutes: u32,
    #[ts(type = "number")]
    pub max_tokens: u64,
    /// `active`, `paused`, `met`, `stopped` o `cancelled`.
    pub state: String,
    pub turns: u32,
    #[ts(type = "number")]
    pub seconds: u64,
    #[ts(type = "number")]
    pub tokens: u64,
    pub note: String,
}

impl From<boetos_tasks::Goal> for GoalView {
    fn from(goal: boetos_tasks::Goal) -> Self {
        Self {
            state: goal.state.as_str().into(),
            text: goal.text,
            conditions: goal.conditions,
            command: goal.command,
            checker: goal.checker,
            max_turns: goal.max_turns,
            max_minutes: goal.max_minutes,
            max_tokens: goal.max_tokens,
            turns: goal.turns,
            seconds: goal.seconds,
            tokens: goal.tokens,
            note: goal.note,
        }
    }
}

/// Privacy choice and extractive digest for the selected chat (panel only).
#[derive(Debug, Serialize, TS)]
pub struct ChatMemoryView {
    pub excluded: bool,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackIpcError {
    /// El motivo supera el máximo permitido.
    InvalidInput,
    /// La tarea o el intento no existe, o el intento no es de esa tarea.
    NotFound,
    Storage,
}

/// Un archivo que se escribiría al exportar un caso (QUAL-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ExportFileInfo {
    /// Nombre dentro del directorio elegido (`diff.patch`, `expected.json`, `respuesta.json`).
    pub name: String,
    /// Tamaño en bytes del contenido completo.
    pub size: u32,
    /// Primeros caracteres del contenido, para revisar antes de confirmar.
    pub preview: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExportCaseIpcError {
    /// La tarea o el intento indicado no existe.
    NotFound,
    /// La tarea no terminó completada: no hay respuesta confirmada que exportar.
    NoConfirmedResult,
    /// Algún archivo destino ya existe; no se sobrescribe nada.
    Conflict,
    /// El directorio no se pudo crear o un archivo no se pudo escribir.
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReviewIpcError {
    /// Parche vacío, demasiado grande o no es un diff unificado de Git en UTF-8.
    InvalidPatch,
    /// El objetivo indicado supera el máximo (uno vacío o en blanco se reemplaza por el del host).
    InvalidObjective,
    /// Los ajustes no pasan la validación al guardarlos.
    InvalidSettings,
    /// Aún no hay ajustes guardados.
    SettingsIncomplete,
    /// Destino remoto sin clave guardada, o clave rechazada por la configuración.
    AuthRequired,
    /// El contexto configurado no deja espacio para la entrada.
    ContextExceeded,
    /// Hay demasiados planes pendientes de confirmar.
    PlansFull,
    /// La selección requeriría más de 32 subtareas.
    TooManyGroups,
    Internal,
}

/// Nivel de razonamiento pedido a un modelo. Solo se admite si el catálogo
/// evaluado lo declara para el par provider+model del perfil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningLevelView {
    Low,
    Medium,
    High,
}

/// Origen del perfil. `Predefined` solo aparece en listados: los predefinidos
/// se derivan en el host y ninguna creación o actualización puede fijarlos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKindView {
    Predefined,
    Permanent,
    Temporary,
}

/// Tipo de ítem del catálogo MCP/skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CatalogKindView {
    McpServer,
    Skill,
}

/// Un perfil vigente. Los temporales llevan `prompt` propio y `expires_at`
/// (segundos Unix, estrictamente futuro); en las otras clases ambos faltan.
/// El `prompt` es instrucción de usuario, no material sensible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProfileView {
    /// Estable y reutilizable tras la baja: una reutilización nunca hereda
    /// asignaciones anteriores.
    pub id: String,
    pub name: String,
    pub kind: ProfileKindView,
    pub provider_id: String,
    pub model: String,
    pub reasoning: ReasoningLevelView,
    /// Prompt propio; presente solo en los temporales.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt: Option<String>,
    /// Vencimiento en segundos Unix; presente solo en los temporales.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "number")]
    pub expires_at: Option<u64>,
}

/// Datos que el panel envía para crear un perfil o reemplazar uno existente.
/// El host valida todo: ids `[a-z0-9_-]` que no empiecen con `predefined-`,
/// textos acotados, temporal con prompt propio y vencimiento futuro, y
/// permanente con prompt y vencimiento nulos.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, TS)]
pub struct ProfileInput {
    /// `[a-z0-9_-]` (1..=100), sin empezar con `predefined-`; no puede cambiar
    /// al actualizar (es la identidad del perfil).
    pub id: String,
    /// 1..=200 caracteres tras recortar espacios; se guarda recortado.
    pub name: String,
    /// Solo `Permanent` o `Temporary`; `Predefined` se rechaza.
    pub kind: ProfileKindView,
    pub provider_id: String,
    pub model: String,
    pub reasoning: ReasoningLevelView,
    /// Obligatorio no vacío en temporales; debe ser nulo en permanentes.
    #[serde(default)]
    #[ts(optional)]
    pub prompt: Option<String>,
    /// Segundos Unix, estrictamente futuro en temporales; nulo en permanentes.
    #[serde(default)]
    #[ts(optional)]
    #[ts(type = "number")]
    pub expires_at: Option<u64>,
}

/// Par provider+model admisible para perfiles, con los niveles de razonamiento
/// que se le pueden pedir. Hoy cada modelo declara solo `Medium` como
/// representación de su comportamiento por defecto —las llamadas no llevan
/// override de razonamiento—; no afirma que la evaluación certificara ese
/// nivel explícitamente y ningún otro nivel se ofrece sin soporte declarado.
/// La lista viene de `modelos.json`; sin catálogo no hay opciones ni perfiles
/// predefinidos derivados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProfileModelOptionView {
    pub provider_id: String,
    pub model: String,
    pub reasoning: Vec<ReasoningLevelView>,
}

/// Perfiles vigentes y opciones admisibles. Los predefinidos derivados van
/// primero (anclados al primer modelo del catálogo evaluado); después los
/// persistentes, en orden de alta. El panel vuelve a pedir esta vista después
/// de cada mutación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProfilesView {
    pub profiles: Vec<ProfileView>,
    pub options: Vec<ProfileModelOptionView>,
}

/// Carpeta de la persona que un servidor aislado puede usar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct McpFolderView {
    pub path: String,
    /// También crear, modificar y borrar; si no, solo leer.
    pub write: bool,
}

/// Permisos de un servidor local aislado. Donde se espera uno, `null` es el modo de confianza.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct McpSandboxView {
    pub network: bool,
    pub folders: Vec<McpFolderView>,
}

/// Operaciones administrativas del panel. Registrar no inicia el ejecutable.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum McpAction {
    List,
    Register {
        name: String,
        version: String,
        command: String,
        args: Vec<String>,
        /// Servidor remoto (https): si viene, `command` va vacío.
        url: Option<String>,
        /// Token Bearer del servidor remoto; va solo al almacén del SO, nunca vuelve a la UI.
        token: Option<String>,
        /// Aislamiento de uno local; `null` en remotos y en modo de confianza.
        sandbox: Option<McpSandboxView>,
    },
    /// Cambia el aislamiento de un servidor local ya registrado.
    Isolate {
        id: String,
        sandbox: Option<McpSandboxView>,
    },
    Discover {
        id: String,
    },
    Enable {
        id: String,
        descriptor: String,
        enabled: bool,
    },
    Remove {
        id: String,
    },
}

/// Una memoria persistente tal como la ve el panel.
#[derive(Debug, Clone, Serialize, TS)]
pub struct MemoryView {
    pub id: String,
    /// `preference`, `fact`, `person`, `project`, `decision`, `procedure` u `other`.
    pub category: String,
    pub title: String,
    pub content: String,
    /// `user` o `agent`.
    pub origin: String,
    /// Conversación de la que salió, si todavía existe en el historial.
    pub source_conversation_id: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
    /// Segundos Unix de vencimiento; `null` es para siempre.
    #[ts(type = "number | null")]
    pub expires_at: Option<u64>,
}

/// Relación entre dos memorias.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct MemoryLinkView {
    pub from_id: String,
    pub to_id: String,
    pub relation: String,
}

/// Memorias vigentes y sus relaciones (el grafo).
#[derive(Debug, Clone, Serialize, TS)]
pub struct MemoryBoard {
    pub items: Vec<MemoryView>,
    pub links: Vec<MemoryLinkView>,
}

/// Operaciones del panel sobre la memoria.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum MemoryAction {
    List,
    /// Agrega una a mano; `keep_days` (mínimo 30) ausente es para siempre.
    Add {
        category: String,
        title: String,
        content: String,
        keep_days: Option<u32>,
    },
    /// Cambia cuánto vive; `null` la hace permanente.
    SetKeep {
        id: String,
        keep_days: Option<u32>,
    },
    Remove {
        id: String,
    },
    Link {
        from_id: String,
        to_id: String,
        relation: String,
    },
    Unlink {
        from_id: String,
        to_id: String,
        relation: String,
    },
}

/// Acceso desde el celular (ADR-0018). Solo el panel: el agente no tiene ninguna.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RemoteAction {
    Get,
    Enable {
        enabled: bool,
    },
    /// Muestra un QR nuevo.
    Pair,
    /// Respuesta de la persona sobre el código que está viendo.
    Confirm {
        code: String,
        accept: bool,
    },
    CancelPairing,
    Forget {
        id: String,
    },
    /// Vuelve a Semiautomático un chat cuyo nivel cambió un celular.
    ResetLevel {
        chat: String,
    },
}

/// Estado del acceso desde el celular.
#[derive(Debug, Serialize, TS)]
pub struct RemoteView {
    pub enabled: bool,
    /// Encendido y con la red abierta.
    pub running: bool,
    pub pairing: RemotePairingView,
    pub devices: Vec<RemoteDeviceView>,
    /// Chats que conservan el nivel que les puso un celular, también uno ya olvidado.
    pub levels: Vec<RemoteLevelView>,
}

/// Un chat cuyo nivel cambió un celular.
#[derive(Debug, Serialize, TS)]
pub struct RemoteLevelView {
    pub chat: String,
    pub title: String,
    /// Nombre del aparato cuando lo cambió; puede estar vacío.
    pub device: String,
    pub level: ApprovalLevel,
}

/// En qué está la vinculación.
#[derive(Debug, Serialize, TS)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RemotePairingView {
    Idle,
    /// `qr_svg` es el dibujo del QR: es un permiso de un solo uso, no se guarda ni se registra.
    Offered {
        qr_svg: String,
        seconds_left: u32,
    },
    Confirm {
        name: String,
        code: String,
    },
}

/// Un celular vinculado.
#[derive(Debug, Serialize, TS)]
pub struct RemoteDeviceView {
    pub id: String,
    pub name: String,
    /// Segundos desde 1970.
    pub added_at: u32,
}

/// Operaciones sobre skills de solo instrucciones; instalar no ejecuta nada.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SkillAction {
    List,
    Install {
        name: String,
        instructions: String,
    },
    /// Aprueba una skill propuesta por un agente.
    Approve {
        id: String,
    },
    Remove {
        id: String,
    },
    /// La persona cambia el texto; el anterior se conserva.
    Edit {
        id: String,
        instructions: String,
    },
    Revert {
        id: String,
        version: u32,
    },
    /// Vuelve a usar una archivada.
    Restore {
        id: String,
    },
}

/// Un texto anterior de una skill.
#[derive(Debug, Serialize, TS)]
pub struct SkillVersionView {
    pub version: u32,
    pub instructions: String,
}

/// Cómo se aprende de los chats.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct LessonSettings {
    /// Repasar los chats quietos sin que se lo pidan.
    pub review: bool,
    /// Aprender sin pedir aprobación.
    pub auto_approve: bool,
    /// Tope diario del repaso.
    pub daily_tokens: u32,
}

impl Default for LessonSettings {
    fn default() -> Self {
        Self {
            review: false,
            auto_approve: false,
            daily_tokens: 20_000,
        }
    }
}

/// Pedido del panel sobre las lecciones.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LessonRequest {
    Get,
    Save {
        settings: LessonSettings,
    },
    /// «Aprender de este chat».
    Learn {
        conversation_id: String,
    },
    Approve {
        skill: String,
    },
    /// `previous` es la versión a recuperar; sin ella, la lección era nueva y se archiva.
    Undo {
        skill: String,
        previous: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LessonView {
    pub settings: LessonSettings,
    /// Tras `learn`: `saved`, `nothing`, `external` o `failed`.
    pub result: Option<String>,
}

/// Skill instalada con su texto.
#[derive(Debug, Serialize, TS)]
pub struct SkillView {
    pub id: String,
    pub name: String,
    pub instructions: String,
    /// "user" o "agent".
    pub origin: String,
    /// Sin aprobar no se inyecta en ningún contexto.
    pub approved: bool,
    pub archived: bool,
    /// Textos anteriores, del más nuevo al más viejo.
    pub versions: Vec<SkillVersionView>,
}
/// El descriptor serializado se devuelve intacto al habilitar para detectar cambios.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct McpToolView {
    pub name: String,
    pub description: String,
    pub schema: String,
    pub descriptor: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct McpServerView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub command: String,
    pub args: Vec<String>,
    /// Dirección del servidor si es remoto.
    pub url: Option<String>,
    /// `null` en remotos y en locales en modo de confianza.
    pub sandbox: Option<McpSandboxView>,
    pub tools: Vec<McpToolView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct McpAuditView {
    pub id: String,
    pub profile_id: String,
    pub item_id: String,
    pub version: String,
    pub tool: String,
    pub state: String,
    pub approved: bool,
    #[ts(type = "number")]
    pub started_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct McpView {
    /// Este sistema puede aislar un servidor local.
    pub isolation: bool,
    pub servers: Vec<McpServerView>,
    pub audit: Vec<McpAuditView>,
}

/// Desafío de una sola llamada, enviado únicamente por el canal solicitante.
#[derive(Serialize, TS)]
pub struct McpApproval {
    pub token: String,
    pub profile_id: String,
    pub name: String,
    pub version: String,
    pub command: String,
    pub args: Vec<String>,
    pub tool: String,
    pub arguments: String,
}

#[derive(Serialize, TS)]
pub struct McpResult {
    pub text: String,
    pub is_error: bool,
}

/// Un ítem registrado del catálogo MCP/skills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CatalogItemView {
    pub id: String,
    pub name: String,
    pub kind: CatalogKindView,
    /// Versión declarada del ítem (p. ej. `1.2.0`).
    pub version: String,
    /// Si el ítem declara ser de solo lectura (relevante para el modo automático).
    pub read_only: bool,
}

/// Resultado de revocar la asignación de un ítem a un perfil: `false` si no
/// estaba asignada (la revocación nunca es error).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
pub struct RevokedItemView {
    pub revoked: bool,
}

/// Resultado de la revocación global de un ítem: cuántas asignaciones se
/// quitaron (0 si no había ninguna).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
pub struct RevokedItemsView {
    pub revoked: u32,
}

/// Errores de los comandos de perfiles y catálogo. `RequestConflict` solo lo
/// producen las creaciones (id ya existente); `NotFound`, perfiles,
/// actualizaciones y asignaciones con perfil o ítem desconocido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ProfileIpcError {
    /// Ya existe un perfil con ese id.
    RequestConflict,
    /// No hay un perfil o un ítem de catálogo con ese id.
    NotFound,
    /// Regla de admisión incumplida: ids o textos inválidos, modelo no
    /// evaluado, nivel de razonamiento no declarado, temporal sin prompt o sin
    /// vencimiento futuro, permanente con prompt o vencimiento, cambio de
    /// identidad o de clase, titular temporal ya vencido.
    InvalidInput,
    /// Persistencia o lectura del catálogo evaluado falló.
    Storage,
}

/// Evento (sin carga) al panel cuando cambian ejecuciones, agentes o disparadores.
pub const ORCHESTRA_EVENT: &str = "orchestra_changed";

/// Invalida la vista de workflows e historial. El evento no transporta datos.
pub const WORKFLOW_CHANGED_EVENT: &str = "workflow_changed";

/// Operaciones del editor sobre las definiciones guardadas.
#[derive(serde::Deserialize, ts_rs::TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WorkflowAction {
    List,
    Get {
        id: String,
    },
    /// Guarda una versión. Si el workflow ya estaba aprobado o activo y la edición
    /// amplía sus permisos, exige confirm_widening (la persona lo confirmó).
    Save {
        definition: Box<boetos_workflows::Workflow>,
        #[serde(default)]
        confirm_widening: bool,
    },
    /// Definición de una versión concreta (diff e historial).
    Version {
        id: String,
        version: u32,
    },
    Approve {
        id: String,
        version: u32,
        /// La persona confirmó dar permiso «siempre» a las herramientas que faltan.
        #[serde(default)]
        #[ts(optional)]
        grant_mcp: Option<bool>,
    },
    Activate {
        id: String,
    },
    Pause {
        id: String,
    },
    Delete {
        id: String,
    },
    /// Definición, problemas de validación y resumen legible de un workflow.
    Describe {
        id: String,
    },
    /// Fichas de todos los componentes del catálogo (paleta, nombres, iconos).
    Catalog,
    /// Plantillas incluidas (definiciones completas) para crear un workflow.
    Templates,
    /// La misma búsqueda de componentes que usa el agente (paleta del editor).
    Search {
        #[serde(default)]
        query: String,
        #[serde(default)]
        category: Option<String>,
    },
    /// Valida una definición sin guardarla (editor, vista JSON, importar).
    Validate {
        definition: Box<boetos_workflows::Workflow>,
    },
}

/// Resumen en lenguaje llano de un workflow, generado desde su definición.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowSummaryView {
    pub triggers: Vec<String>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub sends: Vec<String>,
    pub risk: boetos_workflows::Risk,
    pub cost: String,
    pub permissions: Vec<String>,
}

/// Cambio propuesto por el agente, con su propio resumen: puede pedir más que la versión actual.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowProposalView {
    pub definition: Box<boetos_workflows::Workflow>,
    pub summary: WorkflowSummaryView,
}

/// Datos que necesita la fila del editor para mostrar el último run.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowLatestRun {
    pub state: boetos_workflows::engine::RunState,
    #[ts(type = "number")]
    pub started_at: u64,
}

/// Resultado de una operación del editor; los cambios devuelven la lista vigente.
#[derive(serde::Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowView {
    List {
        workflows: Vec<boetos_workflows::WorkflowSummary>,
        /// Disparadores de la versión vigente, por id de workflow, para la lista.
        triggers: std::collections::BTreeMap<String, Vec<boetos_workflows::TriggerDef>>,
        last_runs: std::collections::BTreeMap<String, WorkflowLatestRun>,
    },
    Definition {
        record: Box<boetos_workflows::WorkflowRecord>,
    },
    Detail {
        record: Box<boetos_workflows::WorkflowRecord>,
        issues: Vec<boetos_workflows::Issue>,
        summary: WorkflowSummaryView,
        versions: Vec<boetos_workflows::WorkflowVersionInfo>,
        /// Cambio que propuso el agente y espera en una tarjeta del chat; todavía no se guardó.
        proposed: Option<Box<WorkflowProposalView>>,
    },
    Catalog {
        components: Vec<boetos_workflows::ComponentSpec>,
    },
    Issues {
        issues: Vec<boetos_workflows::Issue>,
    },
    Hits {
        components: Vec<boetos_workflows::ComponentSummary>,
    },
    Templates {
        templates: Vec<boetos_workflows::Workflow>,
    },
    VersionDefinition {
        version: u32,
        definition: Box<boetos_workflows::Workflow>,
    },
}

/// Disparo manual; `pinned` solo se aplica a pruebas en seco.
#[derive(serde::Deserialize, ts_rs::TS)]
pub struct WorkflowRunInput {
    pub workflow_id: String,
    #[serde(default)]
    pub inputs: serde_json::Value,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub pinned: std::collections::BTreeMap<String, serde_json::Value>,
    pub resume_from: Option<String>,
    /// «Ejecutar hasta aquí»: termina apenas corre este nodo.
    #[serde(default)]
    pub until: Option<String>,
}

/// Identificador y estado inicial de un disparo.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowStarted {
    pub run_id: String,
    pub state: boetos_workflows::engine::RunState,
}

/// Una pausa `human.*` abierta, para responderla desde el panel.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowPause {
    pub workflow_id: String,
    pub workflow_name: String,
    /// El paso en espera: su `input` lleva la pregunta.
    pub step: boetos_workflows::engine::StepRecord,
}

/// Historial reciente de un workflow o detalle de un solo run.
#[derive(serde::Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowRunsView {
    List {
        runs: Vec<boetos_workflows::engine::RunRecord>,
    },
    Detail {
        run: Box<boetos_workflows::engine::RunRecord>,
        steps: Vec<boetos_workflows::engine::StepRecord>,
    },
}

/// Topes e interruptor del planificador, con el cursor de cada disparador con
/// tiempo de los workflows activos.
#[derive(serde::Serialize, ts_rs::TS)]
pub struct WorkflowSchedulerView {
    pub config: boetos_workflows::engine::scheduler::SchedulerConfig,
    pub triggers: Vec<boetos_workflows::engine::scheduler::WorkflowTriggerView>,
}

/// Ajuste del planificador: topes por hora, simultáneos e interruptor global.
#[derive(serde::Deserialize, ts_rs::TS)]
pub struct WorkflowSchedulerInput {
    pub config: boetos_workflows::engine::scheduler::SchedulerConfig,
}
/// Un agente abrió un chat nuevo y/o pide decir algo en voz alta: `{conversation_id, speak}`.
/// El avatar debe desvanecerse porque la app se está cerrando.
pub const AVATAR_VANISH_EVENT: &str = "avatar_vanish";
/// Atajo global de push-to-talk apretado o soltado: `{pressed}`.
pub const PUSH_TO_TALK_EVENT: &str = "push_to_talk";
pub const AGENT_INBOX_EVENT: &str = "agent_inbox";
/// Al avatar: si hay alguna pausa de workflow esperando (`true`/`false`).
pub const WORKFLOW_WAITING_EVENT: &str = "workflow_waiting";
/// Al avatar: etapa de lo delegado desde un chat (`"planning"`, `"delegating"`,
/// `"waiting_for_tool"`, `"consolidating"`) o `null` si no queda nada.
pub const DELEGATION_STAGE_EVENT: &str = "delegation_stage";
/// Al avatar: si en este momento se está observando.
pub const OBSERVING_EVENT: &str = "observing";
/// Al panel: cambió algo de los contactos.
pub const CONTACTS_CHANGED_EVENT: &str = "contacts_changed";

/// Agente configurable; `role` es `"main"` o `"sub"`.
#[derive(Debug, Serialize, TS)]
pub struct AgentView {
    pub id: String,
    pub name: String,
    pub role: String,
    pub system_prompt: String,
    pub model: String,
    pub max_steps: u32,
    pub can_delegate: bool,
    /// Perfil con el que corre; vacío, ninguno.
    pub profile_id: String,
}

/// Datos de un agente a guardar; sin `id` crea un subagente.
#[derive(Debug, Deserialize, TS)]
pub struct AgentInput {
    pub id: Option<String>,
    pub name: String,
    pub system_prompt: String,
    pub model: String,
    pub max_steps: u32,
    pub can_delegate: bool,
    pub profile_id: String,
}

/// Ejecución de un agente; `state` ∈ queued|running|completed|failed|cancelled.
#[derive(Debug, Serialize, TS)]
pub struct RunView {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub parent_run_id: Option<String>,
    /// chat|schedule|hook|delegate.
    pub source: String,
    pub goal: String,
    pub state: String,
    pub result: Option<String>,
    pub error: Option<String>,
    pub steps: u32,
    #[ts(type = "number")]
    pub created_at: u64,
    #[ts(type = "number | null")]
    pub started_at: Option<u64>,
    #[ts(type = "number | null")]
    pub finished_at: Option<u64>,
    /// Proveedor y modelo; `null` si todavía no lo llamó o es anterior al registro.
    pub provider: Option<String>,
    pub model: Option<String>,
    #[ts(type = "number")]
    pub input_tokens: u64,
    #[ts(type = "number")]
    pub output_tokens: u64,
    /// Parte de los tokens se calculó porque el proveedor no los informó.
    pub tokens_estimated: bool,
    /// Perfil y nivel (`low`|`medium`|`high`) con los que corrió; `null` sin perfil.
    pub profile_id: Option<String>,
    pub reasoning: Option<String>,
}

/// Topes de cada ejecución o respuesta, y días de historial que se conservan.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LimitsView {
    /// De 1 a 1440.
    pub max_minutes: u32,
    /// Entrada más salida, de 10 000 a 100 000 000.
    #[ts(type = "number")]
    pub max_tokens: u64,
    /// De 7 a 3650; `null` conserva todo.
    pub keep_days: Option<u32>,
}

/// Historial terminado que una retención borraría.
#[derive(Debug, Clone, Serialize, TS)]
pub struct HistoryCountView {
    #[ts(type = "number")]
    pub tasks: u64,
    #[ts(type = "number")]
    pub runs: u64,
    #[ts(type = "number")]
    pub tool_calls: u64,
    #[ts(type = "number")]
    pub workflow_runs: u64,
    #[ts(type = "number")]
    pub reminders: u64,
}

/// Un recordatorio pendiente o perdido.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ReminderView {
    pub id: u32,
    pub text: String,
    /// Cuándo sonaba o va a sonar, en segundos Unix.
    #[ts(type = "number")]
    pub at: u64,
    /// Su hora pasó sin que se pudiera avisar.
    pub lost: bool,
}

/// Paso del registro; `kind` ∈ model|action|result|note.
#[derive(Debug, Serialize, TS)]
pub struct RunStepView {
    pub ordinal: u32,
    pub kind: String,
    pub text: String,
    #[ts(type = "number")]
    pub created_at: u64,
}

/// Schedule o hook; `kind` ∈ schedule|hook y `origin` ∈ user|agent.
#[derive(Debug, Serialize, TS)]
pub struct TriggerView {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub agent_id: String,
    pub agent_name: String,
    pub prompt: String,
    /// Expresión cron del schedule (5 campos, o 6 con segundos primero; hora local).
    pub cron: Option<String>,
    /// Con qué nivel de aprobación corre.
    pub approval: ApprovalLevel,
    pub event: Option<String>,
    pub enabled: bool,
    pub approved: bool,
    pub origin: String,
    #[ts(type = "number | null")]
    pub next_run_at: Option<u64>,
    #[ts(type = "number | null")]
    pub last_run_at: Option<u64>,
    /// Hora Unix y motivo del último schedule omitido, si hubo uno.
    #[ts(type = "number | null")]
    pub last_skip_at: Option<u64>,
    pub last_skip_reason: Option<String>,
}

/// Resultado de revisar una expresión cron: si sirve y cuándo dispararía.
#[derive(Debug, Serialize, TS)]
pub struct CronPreview {
    /// Se pudo leer (5 o 6 campos válidos).
    pub valid: bool,
    /// Es válida pero dispara más seguido que cada 60 s, así que no se acepta.
    pub too_frequent: bool,
    /// Los próximos disparos (segundos Unix, hora local de la máquina); hasta 3.
    #[ts(type = "Array<number>")]
    pub next: Vec<u64>,
}

/// Sesión de ChatGPT, sin tokens.
#[derive(Debug, Serialize, TS)]
pub struct ChatGptView {
    /// Hay una sesión iniciada.
    pub connected: bool,
    /// Se permitió usar el plan; sin esto no se envía ningún pedido.
    pub plan_enabled: bool,
    /// Hay una cuenta registrada en este equipo, con o sin sesión.
    pub registered: bool,
    /// Correo de esa cuenta.
    pub email: Option<String>,
    /// Falta avisar, por primera vez, que se usa el plan.
    pub show_welcome: bool,
    /// El último cierre de sesión no se pudo confirmar en OpenAI.
    pub revocation_unconfirmed: bool,
}

/// Disparador a crear; `kind` ∈ schedule|hook. Sin `agent_id` despierta al principal.
#[derive(Debug, Deserialize, TS)]
pub struct TriggerInput {
    pub kind: String,
    pub name: String,
    pub agent_id: Option<String>,
    pub prompt: String,
    /// Expresión cron del schedule (5 campos, o 6 con segundos primero; hora local).
    pub cron: Option<String>,
    /// Con qué nivel de aprobación corre.
    pub approval: ApprovalLevel,
    pub event: Option<String>,
}

/// Carpeta de trabajo registrada.
#[derive(Debug, Serialize, TS)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// Operaciones de administración de la orquestación.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum OrchestraAction {
    List,
    SaveAgent {
        agent: AgentInput,
    },
    DeleteAgent {
        id: String,
    },
    CreateTrigger {
        trigger: TriggerInput,
    },
    SetTrigger {
        id: String,
        enabled: bool,
        approve: bool,
    },
    DeleteTrigger {
        id: String,
    },
    StartRun {
        agent_id: String,
        goal: String,
    },
    CancelRun {
        id: String,
    },
    AddProject {
        name: String,
        path: String,
    },
    RemoveProject {
        id: String,
    },
    /// Nivel de los chats nuevos; los que ya existen conservan el suyo.
    SetDefaultApproval {
        level: ApprovalLevel,
    },
    /// Nivel con el que corre un disparador.
    SetTriggerApproval {
        id: String,
        level: ApprovalLevel,
    },
    /// Retira un permiso «siempre» de una acción.
    RevokeActionGrant {
        key: String,
    },
}

/// Foto de la orquestación para el panel.
#[derive(Debug, Serialize, TS)]
pub struct OrchestraView {
    pub agents: Vec<AgentView>,
    pub triggers: Vec<TriggerView>,
    pub runs: Vec<RunView>,
    pub projects: Vec<ProjectView>,
    /// Nivel de aprobación de los chats nuevos.
    pub default_approval: ApprovalLevel,
    /// Permisos «siempre» de acciones (los de herramientas MCP van aparte).
    pub grants: Vec<ActionGrantView>,
    /// Chats con un comando de proyecto corriendo (`chat_cancel` lo detiene).
    pub commands: Vec<String>,
}

/// Permiso «siempre» de una acción del agente.
#[derive(Debug, Serialize, TS)]
pub struct ActionGrantView {
    pub key: String,
    pub label: String,
}

/// Resultado de decidir una propuesta del agente. `text` es lo que el panel guarda en el
/// mensaje de resolución para que el agente lo lea; `ok` es falso si no se pudo aplicar o si
/// la persona detuvo lo que había aprobado (`stopped`), que no es un éxito ni una falla.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ProposalResult {
    pub ok: bool,
    pub text: String,
    pub stopped: bool,
}

/// Operaciones sobre los permisos «siempre» del agente.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum McpGrantAction {
    List,
    Revoke {
        item_id: String,
        tool: String,
        skill: bool,
    },
}

/// Permiso «siempre» del agente para una herramienta MCP, o una skill aprobada de un servidor.
#[derive(Debug, Clone, Serialize, TS)]
pub struct McpGrantView {
    pub item_id: String,
    pub server: String,
    /// Nombre de la herramienta o uri de la skill.
    pub tool: String,
    pub skill: bool,
    /// `false` si el servidor cambió la herramienta desde que se concedió: ya no rige. De una
    /// skill no se sabe sin preguntarle al servidor: es siempre `true`.
    pub valid: bool,
}

/// Evento (sin carga) a avatar y panel cuando cambia el tema activo o la lista de temas.
pub const THEME_EVENT: &str = "theme_changed";
/// El idioma cambió: la ventana de workflows vuelve a pedirlo. Sin datos.
pub const LANGUAGE_EVENT: &str = "language_changed";

/// Un efecto de presencia del tema (aparecer o desaparecer).
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemeEffectView {
    /// `ring`, `burst`, `bubbles`, `glitch` o `fade`.
    pub kind: String,
    pub color: String,
    pub particles: u32,
    pub duration_ms: u32,
}

/// Colores del tema. Los opcionales, si faltan, los deriva el frontend.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemePaletteView {
    pub base: String,
    pub surface: String,
    pub line: String,
    pub ink: String,
    pub muted: String,
    pub accent: String,
    pub accent_ink: String,
    pub bar: Option<String>,
    pub hover: Option<String>,
    pub active: Option<String>,
    pub raised: Option<String>,
    pub raised_hover: Option<String>,
    pub outline: Option<String>,
    /// Fondo de campos de formulario y selectores.
    pub field: Option<String>,
}

/// Elipse de la silueta clicable, en el espacio 200 × 200 del dibujo.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemeEllipseView {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Un tema de personaje ya validado por el host.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemeView {
    pub id: String,
    /// Los integrados no se pueden borrar.
    pub builtin: bool,
    pub name: std::collections::BTreeMap<String, String>,
    pub greeting: std::collections::BTreeMap<String, String>,
    pub palette: ThemePaletteView,
    pub appear: ThemeEffectView,
    pub vanish: ThemeEffectView,
    /// Multiplicador de frecuencia de los sonidos.
    pub pitch: f32,
    /// Forma de onda o vacío para conservar la original.
    pub wave: String,
    /// Vacía: usar la silueta del robot integrado.
    pub silhouette: Vec<ThemeEllipseView>,
    /// SVG validado; `None` en el personaje integrado, que dibuja el frontend.
    pub svg: Option<String>,
}

/// Una carpeta de temas que se omitió y por qué.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemeWarningView {
    pub id: String,
    pub reason: String,
}

/// Todos los temas disponibles, el predeterminado y los avisos de carpetas omitidas.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ThemeListView {
    pub themes: Vec<ThemeView>,
    pub default_id: String,
    pub warnings: Vec<ThemeWarningView>,
}

/// Operaciones del panel sobre los temas.
#[derive(Deserialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ThemeAction {
    List,
    /// Elige el tema por defecto.
    SetDefault {
        id: String,
    },
    /// Borra un tema de la persona (nunca uno integrado).
    Delete {
        id: String,
    },
    /// Abre `<datos>\themes` en el explorador del sistema.
    OpenDir,
    /// Vuelve a leer la carpeta tras agregar o editar temas.
    Reload,
}

/// Usar la PC (ADR-0038): lo elegido, las ventanas abiertas que se pueden autorizar y el registro.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ComputerView {
    /// `false` fuera de Windows.
    pub supported: bool,
    pub enabled: bool,
    pub programs: Vec<String>,
    pub open: Vec<ComputerWindowView>,
    pub log: Vec<ComputerLogView>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ComputerWindowView {
    pub program: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ComputerLogView {
    /// Segundos Unix.
    #[ts(type = "number")]
    pub at: u64,
    pub program: String,
    pub what: String,
    pub result: String,
}

/// Descubrir qué automatizar (ADR-0039).
#[derive(Debug, Clone, Serialize, TS)]
pub struct ObserveView {
    /// `false` fuera de Windows.
    pub supported: bool,
    pub enabled: bool,
    pub paused: bool,
    pub screen_text: bool,
    pub excluded: Vec<String>,
    /// Lo último anotado, del más nuevo al más viejo.
    pub recorded: Vec<ObservedView>,
    /// Cuántas anotaciones hay en total.
    pub total: u32,
    pub proposals: Vec<ObserveProposalView>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ObservedView {
    /// Segundos Unix.
    #[ts(type = "number")]
    pub at: u64,
    pub program: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ObserveProposalView {
    pub key: String,
    /// `sequence` o `request`.
    pub kind: String,
    pub steps: Vec<String>,
    pub times: u32,
    #[ts(type = "number[]")]
    pub when: Vec<u64>,
}

/// Lo que la persona hace con sus contactos (ADR-0040).
#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ContactAction {
    Get,
    Invite {
        name: String,
    },
    Join {
        name: String,
        invite: String,
    },
    Confirm {
        code: String,
        accept: bool,
    },
    Cancel,
    Permit {
        id: String,
        messages: bool,
        schedule: bool,
    },
    Send {
        id: String,
        text: String,
        options: Vec<String>,
    },
    Reply {
        id: String,
        request: String,
        choice: Option<u32>,
    },
    Remove {
        id: String,
        forget: bool,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ContactsView {
    pub name: String,
    /// `idle`, `invited`, `confirm`, `waiting` o `failed`.
    pub state: String,
    pub invite: String,
    /// Nombre de quien quiere vincularse, si se sabe.
    pub peer: String,
    pub code: String,
    pub contacts: Vec<ContactView>,
    pub messages: Vec<ContactMessageView>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ContactView {
    pub id: String,
    pub name: String,
    pub linked: bool,
    pub can_message: bool,
    pub can_schedule: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ContactMessageView {
    pub contact: String,
    pub id: String,
    pub outgoing: bool,
    /// Segundos Unix.
    #[ts(type = "number")]
    pub at: u64,
    pub text: String,
    pub options: Vec<String>,
    pub reply_to: Option<String>,
    pub choice: Option<u32>,
    /// `pending`, `delivered`, `received` o `refused`.
    pub delivery: String,
    pub reason: String,
}

/// Lo que la persona hace con el navegador controlado (ADR-0041).
#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserAction {
    Get,
    SetEnabled {
        enabled: bool,
    },
    /// Abre la ventana para iniciar sesión a mano.
    Show,
    Forget {
        origin: String,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BrowserView {
    /// `false` fuera de Windows.
    pub supported: bool,
    pub enabled: bool,
    /// Sitios con clave guardada; la clave no se puede volver a ver.
    pub logins: Vec<BrowserLoginView>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BrowserLoginView {
    pub origin: String,
    pub user: String,
}

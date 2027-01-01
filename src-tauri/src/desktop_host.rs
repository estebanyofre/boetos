//! Implementación real del puerto [`AgentHost`]: ajustes y MCP sobre los servicios de la app.
//!
//! Lo que el agente pide corre o espera a la persona según el nivel de aprobación del chat
//! ([`approval_for`]). Si espera, no se ejecuta: queda como una *propuesta* guardada en memoria, y el mensaje del asistente lleva un bloque `boetos-proposal`
//! que el panel dibuja como tarjeta. La persona decide con el comando `proposal_resolve`
//! (solo panel); el modelo no tiene forma de resolverla. Una propuesta vence al día y no
//! sobrevive a un reinicio. Los secretos se escriben en la tarjeta y van directo al almacén del
//! SO: nunca pasan por el modelo, SQLite ni el registro.

mod settings;

mod mcp;

mod workflows;

use crate::host_text::clip;

use crate::clock::unix_now;

use mcp::typed_secrets;

use settings::setting_grant;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Instant,
};

use async_trait::async_trait;
use boetos_provider::CancellationToken;
use boetos_tasks::sends_to_others;
use boetos_tasks::{
    AGENT_PROFILE_ID, ActionGrant, ApprovalLevel, BEARER_SECRET, CatalogItem, CatalogKind,
    CatalogRepository, ChangeBlock, Effect, GatewayError, ISOLATION_AVAILABLE, McpSandbox,
    McpServerDefinition, Message, PreferencesPatch, PreferencesRepository, ProposalBlock,
    SandboxFolder, SqliteRepository, ToolGateway, ToolOutcome, Verdict, approval_for, change_fence,
    check_arguments, describe_tool, find_program, is_env_name, is_remote_url, proposal_fence,
    tool_signature,
};
use boetos_workflows::{
    Catalog, PermissionNeed, Risk, SaveWorkflow, StartRequest, Workflow, WorkflowOrigin,
    WorkflowStatus, WorkflowStore, describe,
    engine::{RunStore as _, scheduler::Scheduler},
    max_risk, search, summarize, templates, validate, validate_sub_workflows, widens_any,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_autostart::ManagerExt;
use uuid::Uuid;

use crate::workflow_grants;
use crate::{
    agent_host::{AddServer, AgentHost, CARD_TTL, Outcome},
    cards::{self, Card},
    chat_ipc::ChatService,
    contract::{
        AGENT_OPEN_SETTINGS_EVENT, AGENT_SETTING_EVENT, AVATAR_LABEL, CONVERSATION_MESSAGE_EVENT,
        LANGUAGE_EVENT, LanguageSetting, McpGrantAction, McpGrantView, PANEL_LABEL, ProposalResult,
        WORKFLOWS_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    host_text::english,
    mcp_ipc::{McpService, secret_ref},
    orchestrator::Orchestrator,
    settings_registry::{self, Sensitivity},
    theme_ipc::ThemeService,
    ui_settings::{self, UiSettings},
    voice_ipc::VoiceService,
};

type Reply<T> = Result<T, &'static str>;

/// Propuestas pendientes a la vez; las más viejas se descartan.
const MAX_PENDING: usize = 50;
/// Cambios con «Deshacer» recordados a la vez.
const MAX_UNDO: usize = 50;
/// Lo que se aplica si la persona aprueba.
enum Pending {
    Setting {
        id: String,
        value: Value,
    },
    McpAdd {
        /// Perfil al que se asigna si la persona lo marca.
        profile: String,
        name: String,
        definition: McpServerDefinition,
    },
    McpRemove {
        id: String,
    },
    McpSignIn {
        profile: String,
        id: String,
    },
    /// Entregar una skill del servidor, si sigue siendo la que se mostró.
    McpSkill {
        profile: String,
        server: String,
        uri: String,
        file: Option<String>,
        manifest: String,
        /// Guardar la aprobación, para no volver a pedirla mientras no cambie.
        remember: bool,
    },
    McpTool {
        server: String,
        tool: String,
        enabled: bool,
    },
    McpCall {
        profile: String,
        server: String,
        server_name: String,
        tool: String,
        arguments: Value,
    },
    /// Aprobar (y activar) un workflow propuesto por el agente. Uno nuevo ya quedó
    /// guardado en borrador; un cambio sobre uno que corre viaja en `change` y se
    /// guarda recién acá. `version` es la que había al mostrar la tarjeta.
    Workflow {
        id: String,
        version: u32,
        change: Option<Box<Workflow>>,
    },
}

struct Entry {
    pending: Pending,
    /// Decisiones que ofrece la tarjeta; ninguna otra se acepta.
    buttons: Vec<String>,
    /// Chat donde se mostró la tarjeta; `None` hasta que se publica.
    chat: Option<String>,
    at: Instant,
}

impl Entry {
    /// Si `decision`, tomada desde `chat`, es una de las que ofreció la tarjeta que se mostró
    /// ahí. Una tarjeta sin publicar o de otro chat no se decide.
    fn accepts(&self, decision: &str, chat: &str) -> bool {
        self.chat.as_deref() == Some(chat) && self.buttons.iter().any(|b| b == decision)
    }
}

/// Anfitrión del agente sobre los servicios de escritorio.
pub struct DesktopHost {
    app: AppHandle,
    db: Arc<SqliteRepository>,
    gateway: Arc<ToolGateway>,
    credentials: Arc<CredentialStore>,
    pending: Mutex<HashMap<String, Entry>>,
    /// `id del cambio → (id del ajuste, valor anterior)`.
    undo: Mutex<Vec<(String, String, Value)>>,
}

/// Botones de una tarjeta que se puede permitir una vez o, si `can_remember`, siempre.
fn permission_buttons(can_remember: bool) -> &'static [&'static str] {
    if can_remember {
        &["once", "always", "reject"]
    } else {
        &["once", "reject"]
    }
}

/// `true` si este nivel deja hacer sin preguntar algo que no se puede recordar.
fn allows(level: ApprovalLevel) -> bool {
    approval_for(level, Effect::Write, false) == Verdict::Allow
}

impl DesktopHost {
    /// Compone el anfitrión con los servicios ya registrados y lo deja disponible para el
    /// orquestador y los comandos del panel.
    pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Arc<Self> {
        let host = Arc::new(Self {
            app: app.clone(),
            db,
            gateway: app.state::<McpService>().gateway(),
            credentials: app.state::<DesktopCredentials>().store(),
            pending: Mutex::default(),
            undo: Mutex::default(),
        });
        app.manage(Arc::clone(&host));
        host
    }

    fn emit(&self, event: &str, payload: Value) {
        if let Err(error) = self.app.emit_to(PANEL_LABEL, event, payload) {
            log_warn!("agente: no se pudo avisar al panel ({event}): {error}");
        }
    }

    // ---- Ajustes ----

    // ---- Propuestas ----

    /// Guarda una propuesta pendiente y devuelve el id con el que la cita su tarjeta.
    fn hold(&self, pending: Pending, buttons: &[&str]) -> String {
        let id = format!("pp-{}", Uuid::new_v4().simple());
        let mut map = self.pending.lock().expect("propuestas");
        map.retain(|_, entry| entry.at.elapsed() < CARD_TTL);
        while map.len() >= MAX_PENDING {
            let Some(oldest) = map.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone()) else {
                break;
            };
            map.remove(&oldest);
        }
        map.insert(
            id.clone(),
            Entry {
                pending,
                buttons: buttons.iter().map(|b| (*b).to_owned()).collect(),
                chat: None,
                at: Instant::now(),
            },
        );
        id
    }

    /// Deja `card` a la espera de la persona. `secrets` y `assign` son lo que la tarjeta le pide.
    fn proposal(
        &self,
        pending: Pending,
        card: Card,
        secrets: Vec<String>,
        assign: Option<bool>,
        buttons: &[&str],
    ) -> Outcome {
        let id = self.hold(pending, buttons);
        let block = ProposalBlock {
            id,
            kind: card.kind.into(),
            title: card.title,
            rows: card.rows,
            warning: card.warning,
            secrets,
            assign,
            buttons: buttons.iter().map(|b| (*b).to_owned()).collect(),
        };
        Outcome::Block {
            text: "Le mostré una tarjeta a la persona; todavía no se hizo. Su decisión llega en un bloque boetos-resolution.".into(),
            fence: proposal_fence(&block),
            cuts: true,
        }
    }

    fn take(&self, id: &str) -> Option<Entry> {
        let mut map = self.pending.lock().ok()?;
        let entry = map.remove(id)?;
        (entry.at.elapsed() < CARD_TTL).then_some(entry)
    }

    // ---- Workflows (TK #56) ----

    // ---- MCP ----

    /// Aplica la propuesta aprobada. `secrets` y `assign` vienen de la tarjeta.
    async fn execute(
        &self,
        pending: Pending,
        decision: &str,
        secrets: &BTreeMap<String, String>,
        assign: bool,
    ) -> Result<String, String> {
        match pending {
            Pending::Setting { id, value } => {
                if decision == "always" {
                    self.db
                        .grant_action(setting_grant(&id), unix_now())
                        .await
                        .map_err(|_| "No pude guardar el permiso.".to_owned())?;
                }
                let before = self.read(&id).await.unwrap_or(Value::Null);
                self.apply(&id, &value).await?;
                Ok(format!(
                    "Listo: «{id}» pasó de {} a {}.",
                    settings_registry::display(&before),
                    settings_registry::display(&value)
                ))
            }
            Pending::McpAdd {
                profile,
                name,
                definition,
            } => {
                self.execute_add(&profile, name, definition, secrets, assign)
                    .await
            }
            Pending::McpSignIn { profile, id } => {
                let (item, definition) = self.find(&id).await?;
                self.sign_in_to(&item.id, &definition)
                    .await
                    .map_err(|error| format!("No inicié sesión: {error}."))?;
                let text = format!("Sesión iniciada en «{}».", item.name);
                Ok(self.discover(&profile, item.id, assign, text).await)
            }
            Pending::McpSkill {
                profile,
                server,
                uri,
                file,
                manifest,
                remember,
            } => {
                let cancel = self.stop_token();
                let (item, _) = self.find(&server).await?;
                let skill = self
                    .gateway
                    .skill(&profile, &item.id, &uri, &cancel)
                    .await
                    .map_err(|_| format!("No pude leer esa skill de «{}».", item.name))?;
                if skill.manifest() != manifest {
                    return Err("La skill cambió desde que se mostró: pedila de nuevo.".into());
                }
                if remember {
                    self.gateway
                        .approve_skill(server, uri, manifest)
                        .await
                        .map_err(|_| "No pude guardar la aprobación.".to_owned())?;
                }
                self.skill_text(&profile, &item, &skill, file.as_deref(), &cancel)
                    .await
            }
            Pending::McpRemove { id } => {
                let (item, definition) = self.find(&id).await?;
                self.gateway
                    .remove(item.id.clone())
                    .await
                    .map_err(|_| "No pude quitar el servidor.".to_owned())?;
                let (item_id, count) = (item.id.clone(), definition.secret_env.len());
                let _ = self
                    .secret_job(move |store| {
                        for index in 0..count {
                            let _ = store.delete(&secret_ref(&item_id, index));
                        }
                    })
                    .await;
                Ok(format!("Servidor «{}» quitado.", item.name))
            }
            Pending::McpTool {
                server,
                tool,
                enabled,
            } => {
                let (item, _) = self.find(&server).await?;
                let descriptor = self
                    .gateway
                    .tools(item.id.clone())
                    .await
                    .map_err(|_| "Error de almacenamiento.".to_owned())?
                    .into_iter()
                    .map(|(d, _)| d)
                    .find(|d| d.name == tool)
                    .ok_or_else(|| "La herramienta cambió o ya no existe.".to_owned())?;
                self.gateway
                    .set_enabled(item.id, descriptor, enabled)
                    .await
                    .map_err(|_| "La herramienta cambió o ya no existe.".to_owned())?;
                Ok(format!(
                    "Herramienta «{tool}» {}.",
                    if enabled {
                        "habilitada"
                    } else {
                        "deshabilitada"
                    }
                ))
            }
            Pending::McpCall {
                profile,
                server,
                server_name,
                tool,
                arguments,
            } => {
                let always = decision == "always";
                if always {
                    self.gateway
                        .grant_tool(server.clone(), tool.clone())
                        .await
                        .map_err(|_| {
                            "La herramienta cambió: pedí la llamada de nuevo.".to_owned()
                        })?;
                }
                self.run_call(
                    &profile,
                    &server,
                    &server_name,
                    &tool,
                    arguments,
                    always,
                    &self.stop_token(),
                )
                .await
            }
            Pending::Workflow {
                id,
                version,
                change,
            } => {
                self.approve_workflow(&id, version, change.map(|c| *c))
                    .await?;
                Ok(format!(
                    "Workflow «{id}» aprobado y activo; ya puede dispararse solo."
                ))
            }
        }
    }

    /// Aplica algo que el nivel del chat permite sin preguntar.
    async fn run_now(&self, pending: Pending) -> Result<Outcome, String> {
        self.execute(pending, "once", &BTreeMap::new(), false)
            .await
            .map(Outcome::Done)
    }
}

#[async_trait]
impl AgentHost for DesktopHost {
    fn place_card(&self, id: &str, chat: &str) {
        if let Ok(mut map) = self.pending.lock()
            && let Some(entry) = map.get_mut(id)
        {
            entry.chat = Some(chat.to_owned());
        }
    }

    async fn get_settings(&self, ids: &[String]) -> String {
        DesktopHost::get_settings(self, ids).await
    }

    async fn change_setting(
        &self,
        id: &str,
        value: Value,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        DesktopHost::change_setting(self, id, value, level).await
    }

    async fn list_mcp_skills(&self, profile: &str, server: Option<&str>) -> String {
        DesktopHost::list_mcp_skills(self, profile, server).await
    }

    async fn load_mcp_skill(
        &self,
        profile: &str,
        server: &str,
        uri: &str,
        file: Option<&str>,
        level: ApprovalLevel,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String> {
        DesktopHost::load_mcp_skill(self, profile, server, uri, file, level, cancel).await
    }

    fn open_settings(&self, tab: &str) -> String {
        DesktopHost::open_settings(self, tab)
    }

    async fn list_mcp_servers(&self, profile: &str) -> String {
        DesktopHost::list_mcp_servers(self, profile).await
    }

    async fn list_mcp_tools(
        &self,
        profile: &str,
        server: Option<&str>,
        tool: Option<&str>,
    ) -> String {
        DesktopHost::list_mcp_tools(self, profile, server, tool).await
    }

    async fn add_mcp_server(
        &self,
        profile: &str,
        request: AddServer,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        DesktopHost::add_mcp_server(self, profile, request, level).await
    }

    async fn remove_mcp_server(
        &self,
        server: &str,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        DesktopHost::remove_mcp_server(self, server, level).await
    }

    async fn sign_in_mcp_server(&self, profile: &str, server: &str) -> Result<Outcome, String> {
        DesktopHost::sign_in_mcp_server(self, profile, server).await
    }

    async fn set_mcp_tool(
        &self,
        server: &str,
        tool: &str,
        enabled: bool,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        DesktopHost::set_mcp_tool(self, server, tool, enabled, level).await
    }

    async fn call_mcp_tool(
        &self,
        profile: &str,
        server: &str,
        tool: &str,
        arguments: Value,
        level: ApprovalLevel,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String> {
        DesktopHost::call_mcp_tool(self, profile, server, tool, arguments, level, cancel).await
    }

    // ---- Workflows (TK #56) ----

    async fn find_components(&self, query: &str, category: Option<&str>, limit: u32) -> String {
        DesktopHost::find_components(self, query, category, limit).await
    }

    async fn describe_component(&self, type_id: &str) -> String {
        DesktopHost::describe_component(self, type_id).await
    }

    async fn validate_workflow(&self, definition: Value) -> String {
        DesktopHost::validate_workflow(self, definition).await
    }

    async fn dry_run_workflow(
        &self,
        id: Option<String>,
        definition: Option<Value>,
        inputs: Option<Value>,
        mocks: BTreeMap<String, Value>,
        cancel: &CancellationToken,
    ) -> String {
        DesktopHost::dry_run_workflow(self, id, definition, inputs, mocks, cancel).await
    }

    async fn propose_workflow(
        &self,
        profile: &str,
        definition: Value,
        summary: &str,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        DesktopHost::propose_workflow(self, profile, definition, summary, level).await
    }

    async fn list_workflows(&self) -> String {
        DesktopHost::list_workflows(self).await
    }

    async fn run_workflow(
        &self,
        id: &str,
        inputs: Option<Value>,
        cancel: &CancellationToken,
    ) -> Result<String, String> {
        DesktopHost::run_workflow(self, id, inputs, cancel).await
    }

    async fn workflow_runs(&self, id: &str, limit: u32) -> String {
        DesktopHost::workflow_runs(self, id, limit).await
    }

    async fn pause_workflow(&self, id: &str) -> Result<String, String> {
        DesktopHost::pause_workflow(self, id).await
    }

    fn show_message(&self, message: &Message) {
        self.emit(CONVERSATION_MESSAGE_EVENT, json!(message));
    }
}

impl From<Result<String, String>> for ProposalResult {
    /// `Err` es algo que se aprobó y no se pudo hacer: la tarjeta lo muestra como fallo.
    fn from(result: Result<String, String>) -> Self {
        let ok = result.is_ok();
        let text = result.unwrap_or_else(|why| why);
        let stopped = !ok && text == crate::orchestrator::COMMAND_STOPPED;
        Self { ok, text, stopped }
    }
}

fn panel(window: &WebviewWindow) -> Reply<()> {
    if window.label() == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Actualiza los textos nativos y avisa a todas las ventanas que vuelvan a pedir el idioma.
pub(crate) async fn language_changed(app: &AppHandle) {
    let preferences = app.state::<crate::task_ipc::DesktopTasks>().preferences();
    match preferences.load().await {
        Ok(saved) => {
            crate::host_text::set_language(&saved.language);
            crate::shell::refresh_texts(app);
        }
        Err(error) => log_warn!("no se pudo leer el idioma para los menús: {error}"),
    }
    for window in [AVATAR_LABEL, PANEL_LABEL, WORKFLOWS_LABEL] {
        crate::shell::report(app.emit_to(window, LANGUAGE_EVENT, ()));
    }
}

/// Cambia el idioma de toda la app: ventanas, menús y avisos del sistema (solo panel).
///
/// # Errores
/// `"denied"` desde otra ventana; `"storage"` si no se pudo guardar.
#[tauri::command]
pub async fn set_language(
    window: WebviewWindow,
    host: State<'_, Arc<DesktopHost>>,
    language: LanguageSetting,
) -> Result<(), String> {
    if window.label() != PANEL_LABEL {
        return Err("denied".into());
    }
    host.apply("language", &json!(language))
        .await
        .map_err(|_| "storage".into())
}

/// Idioma de la interfaz (`es` o `en`), para que todas las ventanas usen el mismo.
#[tauri::command]
pub async fn get_language(
    window: WebviewWindow,
    host: State<'_, Arc<DesktopHost>>,
) -> Result<Value, String> {
    if ![AVATAR_LABEL, PANEL_LABEL, WORKFLOWS_LABEL].contains(&window.label()) {
        return Err("denied".into());
    }
    host.read("language").await
}

/// La persona decide una propuesta del agente (solo panel).
///
/// `conversation_id` es el chat desde el que se decide: tiene que ser el que mostró la tarjeta.
/// `decision` es `apply`, `once`, `always` o `reject`; `secrets` lleva los valores que la
/// tarjeta pidió (nombre → valor) y `assign` la casilla «dejar que el agente use este
/// servidor». Devuelve el texto que el panel pone en el mensaje de resolución para el agente.
/// `ok` es falso si no se pudo aplicar; una propuesta vencida o inexistente es `Err("expired")`.
/// `Err("invalid")` si la tarjeta no ofrecía esa decisión o no es de ese chat. Un valor faltante
/// deja la propuesta pendiente para reintentar.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn proposal_resolve(
    window: WebviewWindow,
    host: State<'_, Arc<DesktopHost>>,
    engine: State<'_, Orchestrator>,
    conversation_id: String,
    id: String,
    decision: String,
    secrets: BTreeMap<String, String>,
    assign: bool,
) -> Reply<ProposalResult> {
    panel(&window)?;
    let chat = &conversation_id;
    resolve_proposal(&host, &engine, chat, id, decision, &secrets, assign, None).await
}

/// La decisión sobre una tarjeta, venga del panel o del celular (ver [`proposal_resolve`]).
/// Lo aprobado cuelga de `owner`, si viene: cancelarlo lo detiene.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn resolve_proposal(
    host: &DesktopHost,
    engine: &Orchestrator,
    chat: &str,
    id: String,
    decision: String,
    secrets: &BTreeMap<String, String>,
    assign: bool,
    owner: Option<&CancellationToken>,
) -> Reply<ProposalResult> {
    if !["apply", "once", "always", "reject"].contains(&decision.as_str()) {
        return Err("invalid");
    }
    // La clave que escribió la persona va de la tarjeta al almacén del SO, sin pasar por otro lado.
    let field = |names: [&str; 2]| {
        names
            .iter()
            .find_map(|n| secrets.get(*n))
            .map(String::as_str)
    };
    if let Some(browser) = engine.browser()
        && let Some(result) = browser.resolve_card(
            &id,
            chat,
            decision != "reject",
            field(["usuario", "user"]).zip(field(["contraseña", "password"])),
        )
    {
        return result.map(|text| ProposalResult {
            ok: true,
            stopped: false,
            text,
        });
    }
    if let Some(result) = engine.resolve_held_under(&id, &decision, chat, owner).await {
        return result.map(ProposalResult::from);
    }
    let offered = host
        .pending
        .lock()
        .map_err(|_| "storage")?
        .get(&id)
        .is_none_or(|entry| entry.accepts(&decision, chat));
    if !offered {
        return Err("invalid");
    }
    let Entry {
        pending,
        buttons,
        chat: shown,
        ..
    } = host.take(&id).ok_or("expired")?;
    let workflow = matches!(pending, Pending::Workflow { .. });
    if decision == "reject" {
        if workflow {
            crate::workflow_ipc::changed(&host.app);
        }
        return Ok(ProposalResult {
            ok: true,
            stopped: false,
            text: "La persona rechazó la propuesta; no se hizo ningún cambio. No la repitas salvo que ella lo pida.".into(),
        });
    }
    // Si faltan valores, la tarjeta puede reintentar: se vuelve a guardar la propuesta.
    if let Pending::McpAdd { definition, .. } = &pending
        && typed_secrets(definition)
            .iter()
            .any(|name| secrets.get(name).is_none_or(|v| v.trim().is_empty()))
    {
        host.pending.lock().map_err(|_| "storage")?.insert(
            id,
            Entry {
                pending,
                buttons,
                chat: shown,
                at: Instant::now(),
            },
        );
        return Err("missing_secret");
    }
    let tracked = host
        .db
        .begin_chat_card(chat, &id)
        .await
        .map_err(|_| "storage")?;
    let result = host.execute(pending, &decision, secrets, assign).await;
    if tracked && result.is_ok() {
        engine.confirm_answer_effect(Some(id.clone())).await;
    }
    if result.is_err() {
        log_warn!("agente: propuesta {id} no se pudo aplicar");
    }
    if workflow {
        crate::workflow_ipc::changed(&host.app);
    }
    Ok(result.into())
}

/// Deshace un cambio de ajuste que el agente aplicó (solo panel). `Err("expired")` si ya no
/// se recuerda o se deshizo antes.
#[tauri::command]
pub async fn setting_undo(
    window: WebviewWindow,
    host: State<'_, Arc<DesktopHost>>,
    change_id: String,
) -> Reply<ProposalResult> {
    panel(&window)?;
    let entry = {
        let mut undo = host.undo.lock().map_err(|_| "storage")?;
        undo.iter()
            .position(|(id, _, _)| *id == change_id)
            .map(|index| undo.remove(index))
    };
    let (_, id, before) = entry.ok_or("expired")?;
    Ok(match host.apply(&id, &before).await {
        Ok(()) => ProposalResult {
            ok: true,
            stopped: false,
            text: format!("«{id}» volvió a {}.", settings_registry::display(&before)),
        },
        Err(text) => ProposalResult {
            ok: false,
            text,
            stopped: false,
        },
    })
}

/// Permisos «siempre» del agente: listar o revocar (solo panel).
#[tauri::command]
pub async fn mcp_grants(
    window: WebviewWindow,
    host: State<'_, Arc<DesktopHost>>,
    request: McpGrantAction,
) -> Reply<Vec<McpGrantView>> {
    panel(&window)?;
    let gateway = &host.gateway;
    match request {
        McpGrantAction::List => {}
        McpGrantAction::Revoke {
            item_id,
            tool,
            skill: true,
        } => gateway
            .revoke_skill(item_id, tool)
            .await
            .map_err(|_| "storage")?,
        McpGrantAction::Revoke { item_id, tool, .. } => gateway
            .revoke_grant(item_id, tool)
            .await
            .map_err(|_| "storage")?,
    }
    let tools = gateway.grants().await.map_err(|_| "storage")?;
    let skills = gateway.approved_skills().await.map_err(|_| "storage")?;
    Ok(tools
        .into_iter()
        .map(|g| McpGrantView {
            item_id: g.item_id,
            server: g.server,
            tool: g.tool,
            skill: false,
            valid: g.valid,
        })
        .chain(
            skills
                .into_iter()
                .map(|(item_id, server, uri)| McpGrantView {
                    item_id,
                    server,
                    tool: uri,
                    skill: true,
                    valid: true,
                }),
        )
        .collect())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::mcp::sandbox_for;
    use super::mcp::{authority, command_line, describe_sandbox, resolve_command};
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_stopped_command_is_neither_success_nor_failure() {
        let stopped = ProposalResult::from(Err(crate::orchestrator::COMMAND_STOPPED.to_owned()));
        assert!(!stopped.ok && stopped.stopped);
        let failed = ProposalResult::from(Err("no se pudo".to_owned()));
        assert!(!failed.ok && !failed.stopped);
    }

    #[test]
    fn a_card_is_decided_only_from_the_chat_that_showed_it() {
        let mut entry = Entry {
            pending: Pending::McpRemove { id: "s".into() },
            buttons: vec!["apply".into()],
            chat: None,
            at: Instant::now(),
        };
        assert!(!entry.accepts("apply", "a"), "sin publicar no se decide");
        entry.chat = Some("a".into());
        assert!(entry.accepts("apply", "a"));
        assert!(!entry.accepts("apply", "b"));
        assert!(!entry.accepts("always", "a"));
    }

    #[test]
    fn a_tool_that_reports_an_error_is_a_failure_and_keeps_its_text() {
        let outcome = |is_error| -> ToolOutcome {
            serde_json::from_value(json!({
                "content": [{"type": "text", "text": "detalle"}],
                "is_error": is_error,
            }))
            .unwrap()
        };
        let good = ProposalResult::from(DesktopHost::render(&outcome(false), "srv", "t"));
        assert!(good.ok && good.text.starts_with("Resultado de srv/t."));
        let bad = ProposalResult::from(DesktopHost::render(&outcome(true), "srv", "t"));
        assert!(!bad.ok && bad.text.contains("informó un error") && bad.text.ends_with("detalle"));
    }

    /// El agente no elige el modo: un servidor local suyo queda aislado, con las carpetas ya
    /// comprobadas, y una que no se puede permitir es un error y no una advertencia.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_local_server_added_by_the_agent_is_always_isolated() {
        use boetos_tasks::{McpStdio, allowed_folder};
        let dir = std::env::temp_dir().join(format!("boetos-add-{}", Uuid::new_v4()));
        let (data, notes, out) = (dir.join("datos"), dir.join("notas"), dir.join("salida"));
        for path in [data.join("mcp").as_path(), &notes, &out] {
            std::fs::create_dir_all(path).unwrap();
        }
        let gateway = ToolGateway::new(
            Arc::new(SqliteRepository::open(dir.join("t.db")).await.unwrap()),
            McpStdio::new(data.join("mcp")),
            Vec::new,
            || 100,
        );
        let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
        // Sin indicar nada, el orquestador ya resuelve internet en verdadero: aislado, con
        // internet y sin carpetas.
        let base = AddServer {
            name: "Uno".into(),
            command: "uvx".into(),
            args: vec!["mcp-server-time".into()],
            internet: true,
            ..Default::default()
        };
        let isolated = sandbox_for(&gateway, &base).unwrap().unwrap();
        assert!(isolated.network && isolated.folders.is_empty());
        // Lo que pide el agente llega con la ruta real. La misma carpeta por dos rutas queda una
        // sola vez, y si la pide para leer y para escribir vale la más amplia.
        let again = format!("{}\\..\\notas", data.display());
        for path in [&notes, std::path::Path::new(&again), &out] {
            // El motivo concreto, por si alguna carpeta del entorno de prueba no se puede permitir.
            allowed_folder(path, &data)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
        let asked = AddServer {
            internet: false,
            read_folders: vec![text(&notes), again],
            write_folders: vec![text(&out)],
            ..base.clone()
        };
        let isolated = sandbox_for(&gateway, &asked).unwrap().unwrap();
        let real = |path: &std::path::Path| {
            allowed_folder(path, &data)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        let sorted = |mut folders: Vec<(String, bool)>| {
            folders.sort();
            folders
        };
        assert_eq!(
            sorted(
                isolated
                    .folders
                    .iter()
                    .map(|f| (f.path.clone(), f.write))
                    .collect()
            ),
            sorted(vec![(real(&notes), false), (real(&out), true)])
        );
        let both = AddServer {
            read_folders: vec![text(&notes)],
            write_folders: vec![text(&notes)],
            ..base.clone()
        };
        assert_eq!(
            sandbox_for(&gateway, &both).unwrap().unwrap().folders,
            vec![SandboxFolder {
                path: real(&notes),
                write: true
            }]
        );
        // No vale cualquier carpeta, y un remoto no lleva.
        for bad in [
            AddServer {
                read_folders: vec![text(&dir.join("falta"))],
                ..base.clone()
            },
            AddServer {
                read_folders: vec![text(&data.join("mcp"))],
                ..base.clone()
            },
            AddServer {
                write_folders: vec!["relativa".into()],
                ..base.clone()
            },
        ] {
            let error = sandbox_for(&gateway, &bad).unwrap_err();
            assert!(error.contains("no se puede permitir"), "{error}");
        }
        let remote = AddServer {
            url: Some("https://a.test/mcp".into()),
            read_folders: vec![text(&notes)],
            ..Default::default()
        };
        assert!(
            sandbox_for(&gateway, &remote)
                .unwrap_err()
                .contains("solo para un servidor local")
        );
        let remote = AddServer {
            url: Some("https://a.test/mcp".into()),
            ..Default::default()
        };
        assert_eq!(sandbox_for(&gateway, &remote).unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_agent_is_told_what_an_isolated_server_can_touch() {
        let mut sandbox = McpSandbox::default();
        assert_eq!(
            describe_sandbox(&sandbox),
            "local aislado (internet: no; carpetas: ninguna)"
        );
        sandbox.network = true;
        sandbox.folders = [("C:/a", false), ("C:/b", true)]
            .map(|(path, write)| SandboxFolder {
                path: path.into(),
                write,
            })
            .to_vec();
        assert_eq!(
            describe_sandbox(&sandbox),
            "local aislado (internet: sí; carpetas: lee C:/a, modifica C:/b)"
        );
    }

    #[test]
    fn plain_executables_are_used_directly() {
        let exe = std::env::current_exe().unwrap();
        let (command, args) =
            resolve_command("tool", &["-y".into(), "pkg".into()], |_| Some(exe.clone())).unwrap();
        assert_eq!(command, exe.to_string_lossy());
        assert_eq!(args, ["-y", "pkg"]);
    }

    #[test]
    fn scripts_go_through_cmd_and_operators_are_refused() {
        let script = PathBuf::from(r"C:\nodejs\npx.cmd");
        let found = |_: &str| Some(script.clone());
        // Un .cmd que no existe en disco no se acepta aunque `find` lo devuelva: se prueba la rama pura.
        let result = resolve_command("npx", &["-y".into(), "a&calc".into()], found);
        assert!(result.is_err());
        let (_, args) = {
            // Con un archivo real renombrado a .cmd, la envoltura aparece.
            let dir = std::env::temp_dir().join(format!("boetos-cmd-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("npx.cmd");
            std::fs::write(&file, "@echo off").unwrap();
            let out = resolve_command("npx", &["-y".into(), "pkg".into()], |_| Some(file.clone()))
                .unwrap();
            let _ = std::fs::remove_dir_all(dir);
            out
        };
        assert_eq!(&args[..2], ["/d", "/c"]);
        assert_eq!(&args[3..], ["-y", "pkg"]);
    }

    #[test]
    fn unknown_or_relative_commands_are_rejected() {
        assert!(resolve_command("", &[], |_| None).is_err());
        assert!(resolve_command("nada-que-exista", &[], |_| None).is_err());
        assert!(resolve_command(r"..\evil.exe", &[], |_| Some(PathBuf::from("x"))).is_err());
    }

    #[test]
    fn the_card_text_quotes_arguments_with_spaces() {
        assert_eq!(
            command_line("node", &["a b".into(), "c".into()]),
            r#"node "a b" c"#
        );
        assert_eq!(
            authority("https://mcp.example.com:8443/v1"),
            "mcp.example.com:8443"
        );
    }
}

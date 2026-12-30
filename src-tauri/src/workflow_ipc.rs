//! Composición del motor con SQLite, el proveedor configurado y el IPC.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use boetos_provider::{CancellationToken, ChatMessage, ChatRole};
use boetos_tasks::sends_to_others;
use boetos_tasks::{AGENT_PROFILE_ID, CatalogItem, GatewayError, SqliteRepository};
use boetos_workflows::{
    Catalog, Engine, EngineLimits, SaveWorkflow, StartOutcome, StartRequest, WorkflowOrigin,
    WorkflowStatus, WorkflowStore,
    engine::{
        HttpReply, HttpRequest, LlmReply, LlmRequest, McpReply, NodeHost, RunState, RunStore,
        StepState,
        host::check_domain,
        scheduler::{Scheduler, SchedulerStore, TICK_SECS},
    },
    summarize::{summarize, widens_permissions},
    validate,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_notification::NotificationExt;

use crate::{
    chat_ipc::ChatService,
    contract::{
        AGENT_INBOX_EVENT, AVATAR_LABEL, PANEL_LABEL, WORKFLOW_CHANGED_EVENT,
        WORKFLOW_WAITING_EVENT, WORKFLOWS_LABEL, WorkflowAction, WorkflowPause,
        WorkflowProposalView, WorkflowRunInput, WorkflowRunsView, WorkflowSchedulerInput,
        WorkflowSchedulerView, WorkflowStarted, WorkflowSummaryView, WorkflowView,
    },
    host_text::Text,
    orchestrator::Orchestrator,
    shell, workflow_grants,
};

pub struct WorkflowService {
    db: Arc<SqliteRepository>,
    engine: Engine,
    catalog: Catalog,
    scheduler: Scheduler,
    edits: tokio::sync::Mutex<()>,
}

impl WorkflowService {
    /// El motor, para el anfitrión del agente (ensayos y ejecuciones pedidas).
    pub(crate) fn engine(&self) -> Engine {
        self.engine.clone()
    }

    /// El planificador, para activar o pausar con sus cursores como corresponde.
    pub(crate) fn scheduler(&self) -> Scheduler {
        self.scheduler.clone()
    }
}

/// El planificador, para que el orquestador le reenvíe sus eventos sin que
/// tenga que conocer este módulo: `orchestrator::fire_event` lo consulta.
/// Se registra una sola vez, en `setup`.
static SCHEDULER: std::sync::OnceLock<Arc<Scheduler>> = std::sync::OnceLock::new();

/// Reenvía un evento de la app (`app_started`, `run_completed`, …) a los hooks
/// de workflows. Sin planificador registrado (pruebas sin shell) no hace nada.
pub(crate) fn forward_hook(event: &str, detail: &str) {
    let Some(scheduler) = SCHEDULER.get() else {
        return;
    };
    let scheduler = Arc::clone(scheduler);
    let event = event.to_owned();
    let detail = detail.to_owned();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = scheduler.hook(&event, None, &detail, &[]).await {
            log_warn!("workflows: no se pudieron atender los hooks de «{event}»: {error}");
        }
    });
}

/// Lo que muestra la traza de un paso cuyo servidor pide iniciar sesión.
const SIGN_IN_AGAIN: &str =
    "venció la sesión del servidor MCP: pedile a Boetos en el chat que vuelva a iniciar sesión";

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

struct DesktopWorkflowHost(AppHandle, Arc<SqliteRepository>);

impl DesktopWorkflowHost {
    /// Avisa, una sola vez hasta que vuelva a andar, que `server` pide iniciar sesión. Un
    /// workflow corre sin la persona: no abre el navegador.
    fn track_sign_in<T>(&self, server: &CatalogItem, result: &Result<T, GatewayError>) {
        let expired = match result {
            Ok(_) => false,
            Err(GatewayError::SignIn) => true,
            // Una falla de red no dice nada de la sesión.
            Err(_) => return,
        };
        let service = self.0.state::<crate::mcp_ipc::McpService>();
        if !service.signed_out().note(&server.id, expired) {
            return;
        }
        let body = format!("{} «{}».", Text::SignInAgainHow.get(), server.name);
        if let Err(error) = self
            .0
            .notification()
            .builder()
            .title(Text::SignInAgain.get())
            .body(body)
            .show()
        {
            log_warn!("workflows: no se pudo avisar que venció una sesión MCP: {error}");
        }
    }
}

#[async_trait]
impl NodeHost for DesktopWorkflowHost {
    async fn notify(&self, _key: &str, title: &str, body: &str) -> Result<(), String> {
        self.0
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|_| "no se pudo mostrar el aviso".into())
    }

    async fn speak(&self, _key: &str, text: &str) -> Result<(), String> {
        if self.0.get_webview_window(PANEL_LABEL).is_none() {
            return Err("el panel de reproducción de voz no está disponible".into());
        }
        self.0
            .emit_to(
                PANEL_LABEL,
                AGENT_INBOX_EVENT,
                serde_json::json!({"conversation_id": null, "speak": text}),
            )
            .map_err(|_| "no se pudo enviar el texto al sintetizador".into())
    }

    async fn show_in_panel(&self, _key: &str, title: &str, body: &str) -> Result<(), String> {
        self.0
            .state::<Orchestrator>()
            .open_chat(title, body, false)
            .await
            .map(|_| ())
            .ok_or_else(|| "no se pudo guardar el chat".into())
    }

    async fn llm(&self, _key: &str, request: LlmRequest) -> Result<LlmReply, String> {
        let provider = self.0.state::<ChatService>().provider().await?;
        let mut messages = Vec::new();
        if let Some(content) = request.system {
            messages.push(ChatMessage {
                role: ChatRole::System,
                content,
            });
        }
        if let Some(schema) = request.output_schema {
            messages.push(ChatMessage {
                role: ChatRole::System,
                content: format!("Respondé solo con JSON que cumpla este esquema: {schema}"),
            });
        }
        messages.push(ChatMessage {
            role: ChatRole::User,
            content: request.prompt,
        });
        let reply = boetos_provider::chat_bounded(
            provider.kind,
            provider.base.as_deref(),
            provider.secret.as_ref().map(|secret| secret.as_str()),
            request.model.as_deref().unwrap_or(&provider.model),
            &messages,
            &CancellationToken::new(),
            request.max_tokens.ok_or("falta el presupuesto de salida")?,
        )
        .await;
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                provider.rejected(error).await;
                return Err(crate::chat_ipc::account_code(provider.kind, error.code()).into());
            }
        };
        // Los compatibles pueden omitir el consumo. En ese caso usamos un
        // estimado conservador por bytes y no registramos el contenido en logs.
        let (input_tokens, output_tokens) = reply.usage.map_or_else(
            || {
                (
                    messages
                        .iter()
                        .map(|message| message.content.len() as u64)
                        .sum(),
                    reply.text.len() as u64,
                )
            },
            |usage| (usage.input_tokens, usage.output_tokens),
        );
        let text = match provider.secret.as_ref() {
            Some(secret) => reply.text.replace(secret.as_str(), "[credencial omitida]"),
            None => reply.text,
        };
        Ok(LlmReply {
            text,
            input_tokens,
            output_tokens,
        })
    }

    /// Llama a una herramienta MCP por la misma pasarela del agente: solo si
    /// está habilitada, asignada y permitida: al activar el workflow o con «siempre».
    async fn mcp_call(
        &self,
        key: &str,
        server: &str,
        tool: &str,
        arguments: serde_json::Value,
        read_only: bool,
    ) -> Result<McpReply, String> {
        let gateway = self.0.state::<crate::mcp_ipc::McpService>().gateway();
        let wanted = server.trim().to_lowercase();
        let found = gateway
            .agent_tools(AGENT_PROFILE_ID)
            .await
            .map_err(|_| "error de almacenamiento al buscar la herramienta".to_owned())?
            .into_iter()
            .find(|candidate| {
                candidate.descriptor.name == tool
                    && (candidate.server.id == server.trim()
                        || candidate.server.name.to_lowercase() == wanted)
            })
            .ok_or_else(|| {
                format!("no hay una herramienta habilitada «{server}:{tool}» (Ajustes › MCP)")
            })?;
        if sends_to_others(tool) {
            return Err(format!(
                "«{server}:{tool}» envía o invita a terceros y un workflow no puede pedir tu aprobación para eso: hacelo desde el chat."
            ));
        }
        // La clave empieza con el id de la ejecución raíz: manda el permiso de ese workflow.
        let run = key.split(':').next().unwrap_or_default().to_owned();
        if !found.granted
            && !self
                .1
                .workflow_tool_granted(run, found.server.id.clone(), tool.to_owned())
                .await
                .map_err(|_| "error de almacenamiento al revisar el permiso".to_owned())?
        {
            return Err(format!(
                "este workflow no tiene permiso para usar «{server}:{tool}», o la herramienta cambió: volvé a aprobarlo"
            ));
        }
        if read_only && !found.descriptor.annotations.read_only {
            return Err(format!(
                "el servidor no declara «{tool}» de solo lectura: usá «Llamar a una herramienta MCP»"
            ));
        }
        let outcome = gateway
            .agent_call(
                AGENT_PROFILE_ID,
                found.server.id.clone(),
                tool.to_owned(),
                arguments,
                &CancellationToken::new(),
                found.granted,
            )
            .await;
        self.track_sign_in(&found.server, &outcome);
        let outcome = outcome.map_err(|error| match error {
            GatewayError::Denied => {
                "la herramienta ya no está habilitada o se revocó el permiso".to_owned()
            }
            GatewayError::Declined => "la llamada no fue aprobada".to_owned(),
            GatewayError::Cancelled => "la llamada se canceló".to_owned(),
            GatewayError::SignIn => SIGN_IN_AGAIN.to_owned(),
            GatewayError::Transport => "falló la comunicación con el servidor MCP".to_owned(),
            GatewayError::Store(_) => "error de almacenamiento".to_owned(),
        })?;
        Ok(McpReply {
            text: outcome.text(),
            is_error: outcome.is_error,
        })
    }

    /// Lee un recurso de un servidor asignado al agente, identificado por id o nombre.
    async fn mcp_read_resource(
        &self,
        _key: &str,
        server: &str,
        uri: &str,
    ) -> Result<McpReply, String> {
        let gateway = self.0.state::<crate::mcp_ipc::McpService>().gateway();
        let storage = |_| "error de almacenamiento al buscar el servidor".to_owned();
        let assigned = gateway
            .assigned_servers(AGENT_PROFILE_ID)
            .await
            .map_err(storage)?;
        let wanted = server.trim().to_lowercase();
        let found = gateway
            .servers()
            .await
            .map_err(storage)?
            .into_iter()
            .find(|(item, _)| {
                assigned.contains(&item.id)
                    && (item.id == server.trim() || item.name.to_lowercase() == wanted)
            })
            .ok_or_else(|| {
                format!("el servidor MCP «{server}» no está asignado al agente (Ajustes > MCP)")
            })?;
        let outcome = gateway
            .read_resource(
                AGENT_PROFILE_ID,
                found.0.id.clone(),
                uri.to_owned(),
                &CancellationToken::new(),
            )
            .await;
        self.track_sign_in(&found.0, &outcome);
        let outcome = outcome.map_err(|error| match error {
            GatewayError::Denied => "se revocó el acceso a ese servidor".to_owned(),
            GatewayError::Cancelled => "la lectura se canceló".to_owned(),
            GatewayError::Store(_) => "la URI no es válida o falló el almacenamiento".to_owned(),
            GatewayError::SignIn => SIGN_IN_AGAIN.to_owned(),
            _ => "el servidor MCP no pudo leer ese recurso".to_owned(),
        })?;
        Ok(McpReply {
            text: outcome.text(),
            is_error: outcome.is_error,
        })
    }

    async fn clipboard_read(&self, _key: &str) -> Result<String, String> {
        crate::desktop_open::clipboard_read().await
    }

    async fn clipboard_write(&self, _key: &str, text: &str) -> Result<(), String> {
        crate::desktop_open::clipboard_write(text.to_owned()).await
    }

    async fn open_url(&self, _key: &str, url: &str) -> Result<(), String> {
        crate::desktop_open::url(url)
    }

    async fn open_app(&self, _key: &str, path: &str) -> Result<(), String> {
        crate::desktop_open::app(std::path::Path::new(path))
    }

    async fn http(&self, _key: &str, request: HttpRequest) -> Result<HttpReply, String> {
        let allowed = request.allowed_domains.clone();
        let fetched = boetos_provider::fetch::fetch(
            &boetos_provider::fetch::FetchRequest {
                method: request.method,
                url: request.url,
                headers: request.headers,
                body: request.body,
                timeout_ms: request.timeout_ms,
                max_bytes: request.max_bytes,
            },
            |url| check_domain(url, &allowed),
        )
        .await?;
        Ok(HttpReply {
            status: fetched.status,
            body: fetched.body,
            truncated: fetched.truncated,
        })
    }
}

/// Registra el servicio después de chat y orquestación. Si la recuperación de
/// SQLite falla, devuelve ese error al arranque antes de admitir ejecuciones.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let catalog = Catalog::builtin();
    let engine = Engine::new(
        db.clone(),
        db.clone(),
        Arc::new(DesktopWorkflowHost(app.clone(), db.clone())),
        catalog.clone(),
        EngineLimits::default(),
    );
    tauri::async_runtime::block_on(engine.recover())?;
    let config = tauri::async_runtime::block_on(db.config())?;
    let scheduler = Scheduler::new(engine.clone(), db.clone(), config).on_schedule_missed({
        let app = app.clone();
        move |name, at, reason| {
            let detail = crate::host_text::schedule_miss(name, at, reason);
            if let Err(error) = app
                .notification()
                .builder()
                .title(Text::ScheduleMissed.get())
                .body(detail)
                .show()
            {
                log_warn!("workflows: no se pudo mostrar el aviso del sistema: {error}");
            }
            changed(&app);
        }
    });
    let _ = SCHEDULER.set(Arc::new(scheduler.clone()));
    // El webhook usa el almacén del SO; el vigilante de carpetas no lo necesita.
    if let Some(credentials) = app.try_state::<crate::credential_ipc::DesktopCredentials>() {
        crate::local_triggers::spawn_webhook(scheduler.clone(), credentials.store());
    } else {
        log_warn!("workflows: sin almacén de credenciales, el webhook local no arranca");
    }
    let mut events = engine.subscribe();
    let handle = app.clone();
    let waiting_db = db.clone();
    tauri::async_runtime::spawn(async move {
        while let Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) =
            events.recv().await
        {
            changed(&handle);
            if let Ok(runs) = waiting_db.list_waiting().await {
                shell::report(handle.emit_to(
                    AVATAR_LABEL,
                    WORKFLOW_WAITING_EVENT,
                    !runs.is_empty(),
                ));
            }
        }
    });
    // El reloj del planificador: el primer tick recupera según `catchup`
    // lo que se perdió con el equipo apagado o suspendido.
    let ticking = scheduler.clone();
    tauri::async_runtime::spawn(async move {
        let mut recovering = true;
        loop {
            if let Err(error) = ticking.tick(unix_now(), recovering).await {
                log_warn!("workflows: el tick del planificador falló: {error}");
            }
            recovering = false;
            tokio::time::sleep(std::time::Duration::from_secs(TICK_SECS)).await;
        }
    });
    // Los runs reales que terminan encadenan `workflow_finished`/`workflow_failed`.
    if let Some(mut finished) = engine.finished() {
        let announce = scheduler.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(run) = finished.recv().await {
                if let Err(error) = announce.announce(&run).await {
                    log_warn!("workflows: no se pudieron encadenar hooks tras un run: {error}");
                }
            }
        });
    }
    app.manage(WorkflowService {
        db,
        engine,
        catalog,
        scheduler: scheduler.clone(),
        edits: Default::default(),
    });
    crate::local_triggers::spawn_watcher(scheduler, app.clone());
    Ok(())
}

/// Invalida la vista autorizada al cambiar definiciones o historial.
pub(crate) fn changed(app: &AppHandle) {
    for label in [PANEL_LABEL, WORKFLOWS_LABEL] {
        shell::report(app.emit_to(label, WORKFLOW_CHANGED_EVENT, ()));
    }
}

/// Despierta el vigilante si se modificó o borró la definición `id`, sin depender de eventos de runs.
pub(crate) fn definition_changed(app: &AppHandle, id: &str) {
    if let Some(service) = app.try_state::<WorkflowService>() {
        service.scheduler.invalidate_watchers(id);
    }
}

/// Autoriza el único cliente de este TK en el shell además de la ACL de Tauri.
fn authorize(window: &WebviewWindow) -> Result<(), String> {
    if [PANEL_LABEL, WORKFLOWS_LABEL].contains(&window.label()) {
        Ok(())
    } else {
        Err("forbidden".into())
    }
}

/// Resumen legible de una definición, con lo que hacen sus sub-workflows.
async fn summary_view(
    db: &SqliteRepository,
    catalog: &Catalog,
    definition: &boetos_workflows::Workflow,
) -> WorkflowSummaryView {
    let all = workflow_grants::whole(db, definition).await;
    let text = summarize(&all, catalog, crate::host_text::english());
    WorkflowSummaryView {
        triggers: text.triggers,
        reads: text.reads,
        writes: text.writes,
        sends: text.sends,
        risk: text.risk,
        cost: text.cost,
        permissions: text.permissions,
    }
}

/// Lista, lee o modifica definiciones. Aprobar exige la versión que se revisó;
/// las modificaciones IPC se serializan para que guardar y aprobar no se crucen.
#[tauri::command]
pub async fn workflow_manage(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    request: WorkflowAction,
) -> Result<WorkflowView, String> {
    authorize(&window)?;
    let _edit = service.edits.lock().await;
    let db = service.db.as_ref();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    match request {
        WorkflowAction::List => {}
        WorkflowAction::Get { id } => {
            let record = db
                .get(&id)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("not_found")?;
            return Ok(WorkflowView::Definition {
                record: Box::new(record),
            });
        }
        WorkflowAction::Describe { id } => {
            let record = db
                .get(&id)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("not_found")?;
            let issues = validate(&record.definition, &service.catalog);
            let summary = summary_view(db, &service.catalog, &record.definition).await;
            let versions = db.versions(&id).await.map_err(|error| error.to_string())?;
            let proposed = window
                .app_handle()
                .try_state::<Arc<crate::desktop_host::DesktopHost>>()
                .and_then(|host| host.proposed(&id, record.summary.current_version));
            let proposed = match proposed {
                Some(definition) => Some(Box::new(WorkflowProposalView {
                    summary: summary_view(db, &service.catalog, &definition).await,
                    definition: Box::new(definition),
                })),
                None => None,
            };
            return Ok(WorkflowView::Detail {
                proposed,
                record: Box::new(record),
                issues,
                summary,
                versions,
            });
        }
        WorkflowAction::Catalog => {
            return Ok(WorkflowView::Catalog {
                components: service.catalog.iter().cloned().collect(),
            });
        }
        WorkflowAction::Templates => {
            return Ok(WorkflowView::Templates {
                templates: boetos_workflows::templates(),
            });
        }
        WorkflowAction::Search { query, category } => {
            let wanted = category
                .as_deref()
                .and_then(boetos_workflows::Category::parse);
            return Ok(WorkflowView::Hits {
                components: boetos_workflows::search(&service.catalog, &query, wanted, 40),
            });
        }
        WorkflowAction::Validate { definition } => {
            return Ok(WorkflowView::Issues {
                issues: validate(&definition, &service.catalog),
            });
        }
        WorkflowAction::Version { id, version } => {
            let definition = db
                .get_version(&id, version)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("not_found")?;
            return Ok(WorkflowView::VersionDefinition {
                version,
                definition: Box::new(definition),
            });
        }
        WorkflowAction::Save {
            definition,
            confirm_widening,
        } => {
            // Una edición de la persona que amplía permisos de un workflow ya aprobado o
            // activo no pasa sin su confirmación explícita (vuelve a draft igual).
            if let Some(current) = db
                .get(&definition.id)
                .await
                .map_err(|error| error.to_string())?
                && current.summary.status != WorkflowStatus::Draft
                && !confirm_widening
                && widens_permissions(&current.definition, &definition)
            {
                return Err("widens_permissions".into());
            }
            let saved = db
                .save(SaveWorkflow {
                    definition: *definition,
                    author: WorkflowOrigin::User,
                    now,
                })
                .await
                .map_err(|error| error.to_string())?;
            definition_changed(window.app_handle(), &saved.summary.id);
            changed(window.app_handle());
        }
        WorkflowAction::Delete { id } => {
            if service.engine.has_live(&id).await {
                return Err("el workflow tiene ejecuciones en marcha".into());
            }
            db.delete(&id).await.map_err(|error| error.to_string())?;
            definition_changed(window.app_handle(), &id);
            changed(window.app_handle());
        }
        action => {
            let (id, status) = match action {
                WorkflowAction::Approve {
                    id,
                    version,
                    grant_mcp,
                } => {
                    let record = db
                        .get(&id)
                        .await
                        .map_err(|error| error.to_string())?
                        .ok_or("not_found")?;
                    if record.summary.current_version != version {
                        return Err("la versión cambió desde la revisión".into());
                    }
                    if let Some(issue) = validate(&record.definition, &service.catalog).first() {
                        return Err(format!("{}: {}", issue.path, issue.message));
                    }
                    let gateway = window
                        .app_handle()
                        .state::<crate::mcp_ipc::McpService>()
                        .gateway();
                    let all = workflow_grants::whole(db, &record.definition).await;
                    let grants = workflow_grants::check(db, &gateway, &all).await?;
                    if !grants.unavailable.is_empty() {
                        return Err(workflow_grants::unavailable_message(&grants.unavailable));
                    }
                    if !grants.missing.is_empty() && grant_mcp != Some(true) {
                        return Err(format!("needs_grants:{}", grants.missing.join("\n")));
                    }
                    workflow_grants::grant(db, &id, grants).await?;
                    (id, WorkflowStatus::Approved)
                }
                WorkflowAction::Activate { id } => {
                    // Uno inválido quedaría «activo» sin correr nunca: el planificador lo saltea.
                    let record = db
                        .get(&id)
                        .await
                        .map_err(|error| error.to_string())?
                        .ok_or("not_found")?;
                    if let Some(issue) = validate(&record.definition, &service.catalog).first() {
                        return Err(format!("{}: {}", issue.path, issue.message));
                    }
                    (id, WorkflowStatus::Active)
                }
                WorkflowAction::Pause { id } => (id, WorkflowStatus::Paused),
                _ => unreachable!(),
            };
            // Activar reinicia los cursores e invalida las carpetas; los demás cambios
            // de estado también actualizan la lista que guarda el vigilante.
            service
                .scheduler
                .set_status(&id, status, now)
                .await
                .map_err(|error| error.to_string())?;
            changed(window.app_handle());
        }
    }
    let workflows = db.list().await.map_err(|error| error.to_string())?;
    let mut triggers = std::collections::BTreeMap::new();
    for item in &workflows {
        if let Some(record) = db.get(&item.id).await.map_err(|error| error.to_string())? {
            triggers.insert(item.id.clone(), record.definition.triggers);
        }
    }
    Ok(WorkflowView::List {
        workflows,
        triggers,
    })
}

/// Inicia un run manual o una prueba en seco. Devuelve el id y estado inicial.
#[tauri::command]
pub async fn workflow_run(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    request: WorkflowRunInput,
) -> Result<WorkflowStarted, String> {
    authorize(&window)?;
    let _edit = service.edits.lock().await;
    let outcome = service
        .engine
        .start(StartRequest {
            workflow_id: request.workflow_id,
            inputs: request.inputs,
            dry_run: request.dry_run,
            pinned: request.pinned,
            resume_from: request.resume_from,
            until: request.until,
            ..Default::default()
        })
        .await
        .map_err(|error| error.to_string())?;
    let (run_id, state) = match outcome {
        StartOutcome::Started { run_id } => (run_id, RunState::Running),
        StartOutcome::Queued { run_id } => (run_id, RunState::Queued),
        StartOutcome::Ignored { run } => (run.id, run.state),
    };
    Ok(WorkflowStarted { run_id, state })
}

/// Lee hasta 100 ejecuciones del workflow o el detalle identificado por `run_id`.
#[tauri::command]
pub async fn workflow_runs(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    workflow_id: String,
    run_id: Option<String>,
) -> Result<WorkflowRunsView, String> {
    authorize(&window)?;
    let db = service.db.as_ref();
    if let Some(id) = run_id {
        let run = db
            .get_run(&id)
            .await
            .map_err(|error| error.to_string())?
            .filter(|run| run.workflow_id == workflow_id)
            .ok_or("not_found")?;
        let steps = db.steps(&id).await.map_err(|error| error.to_string())?;
        return Ok(WorkflowRunsView::Detail {
            run: Box::new(run),
            steps,
        });
    }
    let runs = db
        .list_runs(&workflow_id, 100)
        .await
        .map_err(|error| error.to_string())?;
    Ok(WorkflowRunsView::List { runs })
}

/// Las pausas `human.*` abiertas, de la más vieja a la más nueva.
///
/// # Errores
/// `"forbidden"` fuera del panel y de la ventana de workflows; texto si falla
/// la lectura.
#[tauri::command]
pub async fn workflow_pauses(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
) -> Result<Vec<WorkflowPause>, String> {
    authorize(&window)?;
    let db = service.db.as_ref();
    let mut pauses = Vec::new();
    for run in db.list_waiting().await.map_err(|error| error.to_string())? {
        let name = db
            .get(&run.workflow_id)
            .await
            .map_err(|error| error.to_string())?
            .map_or_else(|| run.workflow_id.clone(), |record| record.summary.name);
        let steps = db.steps(&run.id).await.map_err(|error| error.to_string())?;
        pauses.extend(
            steps
                .into_iter()
                .filter(|step| step.state == StepState::Waiting)
                .map(|step| WorkflowPause {
                    workflow_id: run.workflow_id.clone(),
                    workflow_name: name.clone(),
                    step,
                }),
        );
    }
    Ok(pauses)
}

/// Si hay alguna pausa esperando: lo único que el avatar necesita saber.
///
/// # Errores
/// `"forbidden"` fuera del avatar; texto si falla la lectura.
#[tauri::command]
pub async fn workflow_waiting(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
) -> Result<bool, String> {
    if window.label() != AVATAR_LABEL {
        return Err("forbidden".into());
    }
    let runs = service
        .db
        .list_waiting()
        .await
        .map_err(|error| error.to_string())?;
    Ok(!runs.is_empty())
}

/// Responde la pausa `human.*` abierta en el paso `path` del run. Solo desde el
/// panel o la ventana de workflows: es la persona quien decide, no el agente.
///
/// # Errores
/// `"forbidden"` desde otra ventana; texto si el paso ya no espera o la
/// respuesta no sirve (en ese caso la pausa sigue abierta).
#[tauri::command]
pub async fn workflow_answer(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    run_id: String,
    path: String,
    accept: bool,
    value: Option<serde_json::Value>,
) -> Result<(), String> {
    authorize(&window)?;
    service
        .engine
        .answer(&run_id, &path, accept, value.unwrap_or_default())
}

/// Cancela el run por id. Devuelve `false` si no estaba vivo.
#[tauri::command]
pub async fn workflow_cancel(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    run_id: String,
) -> Result<bool, String> {
    authorize(&window)?;
    Ok(service.engine.cancel(&run_id).await)
}

/// Topes e interruptor del planificador y el cursor de cada disparador con
/// tiempo, para mostrar cuándo dispara cada workflow.
#[tauri::command]
pub async fn workflow_scheduler(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
) -> Result<WorkflowSchedulerView, String> {
    authorize(&window)?;
    let (config, triggers) = service
        .scheduler
        .view()
        .await
        .map_err(|error| error.to_string())?;
    Ok(WorkflowSchedulerView { config, triggers })
}

/// Cambia topes e interruptor («pausar todos los workflows») y los guarda.
#[tauri::command]
pub async fn workflow_scheduler_set(
    window: WebviewWindow,
    service: State<'_, WorkflowService>,
    request: WorkflowSchedulerInput,
) -> Result<WorkflowSchedulerView, String> {
    authorize(&window)?;
    service
        .scheduler
        .configure(request.config)
        .await
        .map_err(|error| error.to_string())?;
    changed(window.app_handle());
    workflow_scheduler(window, service).await
}

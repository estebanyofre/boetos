//! Motor de orquestación: el agente principal conversa y coordina, los
//! subagentes ejecutan en segundo plano, y los schedules y hooks los despiertan.
//!
//! El modelo pide acciones ([`boetos_tasks::Action`]) con funciones nativas si el
//! proveedor las admite o con bloques `boetos-action`; este módulo decide qué se
//! permite. Si arma mal una, se le explica y se le da otra oportunidad. Todas son internas: no tocan archivos,
//! red ni procesos. Con la autonomía activada (por defecto) lo que un agente crea
//! (schedules, hooks, skills, trabajos de terminal) rige de inmediato; con ella
//! desactivada queda pendiente hasta que la persona lo apruebe. Los disparos
//! automáticos tienen un tope por hora en ambos casos.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use boetos_provider::{
    CancellationToken, ChatDiagnostic, ChatMessage, ChatReply, ChatRole, ChatTurn, ProviderError,
    ToolSpec, supports_tools,
};
use boetos_tasks::{
    Action, ActionGroup, ActionProblem, ActionScope, Agent, AgentDraft, CliJob, CliState, CliTool,
    ConversationRepository, DAY_SECS, Exit, FenceFilter, Lesson, MAX_ACTIONS_PER_REPLY,
    MAX_GOAL_CHARS, MIN_KEEP_DAYS, Memory, MemoryCategory, MemoryDraft, MessageRole, Origin,
    Project, RepositoryError, Run, RunSource, RunState, SavedSkill, SqliteRepository, StepKind,
    TriggerDraft, TriggerKind, action_help, action_tools, decode_action, find_program, git_status,
    groups_for, lesson, neutralize_reserved_fences, normalize_questions, parse_reply,
    questions_fence, recent_files, run_process, running_tools,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Semaphore;

use crate::{
    agent_host::{AddServer, AgentHost, Outcome},
    chat_ipc::{ChatService, Provider, account_code, chat_failure},
    contract::{AGENT_INBOX_EVENT, ORCHESTRA_EVENT, PANEL_LABEL},
    shell,
};

/// Ejecuciones de subagentes simultáneas; las demás esperan en cola.
const CONCURRENT_RUNS: usize = 4;
/// Ejecuciones vivas (en cola o corriendo) que se admiten a la vez.
const MAX_LIVE_RUNS: usize = 12;
/// Disparos automáticos (schedules y hooks) por hora.
const AUTOMATIC_PER_HOUR: usize = 30;
/// Segundos entre revisiones de schedules.
const TICK_SECS: u64 = 30;
/// Segundos sin salida tras los cuales un trabajo de terminal se considera detenido.
const CLI_STALL_SECS: u64 = 300;
/// Trabajos de terminal vivos que se admiten a la vez.
const MAX_LIVE_CLI: usize = 6;
/// Tope de caracteres de un resultado de acción devuelto al modelo.
const MAX_RESULT_CHARS: usize = 3_000;
/// Ídem para las acciones del anfitrión: sus fichas y errores no sirven recortados.
const MAX_HOST_RESULT_CHARS: usize = 12_000;
/// Rondas extra seguidas que se le dan al modelo tras armar mal una acción o no contestar.
const MAX_CORRECTIONS: u32 = 2;
/// Mensajes de la persona que se miran para adelantar grupos de acciones.
const HINT_MESSAGES: usize = 3;
const MAIN_NAME: &str = "Boetos";
const MAIN_PROMPT: &str = "Sos Boetos, el agente principal de la persona en su escritorio. \
Conversás con ella en el idioma que use, de forma clara y breve, y coordinás el trabajo: \
podés delegar tareas en subagentes y supervisarlos, programar tareas repetidas (schedules), \
reaccionar a eventos (hooks) y guardar skills. Si una tarea falla o descubrís una forma mejor \
de hacerla, proponé una skill o un hook que ayude a no repetir el error. \
Solo contás con las acciones descriptas: no afirmes haber hecho nada que no hayas ejecutado.";

/// Aviso del sistema operativo: título y texto.
type AlertFn = Box<dyn Fn(&str, &str) + Send + Sync>;
/// Entrega al panel un chat nuevo (su id) y/o un texto a leer en voz alta.
type InboxFn = Box<dyn Fn(Option<String>, Option<String>) + Send + Sync>;
type Boxed = Pin<Box<dyn Future<Output = ()> + Send>>;
type ProviderFuture = Pin<Box<dyn Future<Output = Result<Provider, &'static str>> + Send>>;

struct Inner {
    /// Si es verdadero, lo que crea un agente rige de inmediato (sin aprobación).
    autonomy: AtomicBool,
    /// Archivo donde se recuerda la elección entre sesiones.
    autonomy_file: OnceLock<PathBuf>,
    db: Arc<SqliteRepository>,
    /// Ajustes y MCP del anfitrión; ausente en las pruebas que no los usan.
    host: OnceLock<Arc<dyn AgentHost>>,
    /// Avisa al panel que algo cambió.
    notify: Box<dyn Fn() + Send + Sync>,
    /// Aviso del sistema operativo (título, texto) para lo que necesita atención.
    alert: AlertFn,
    /// Avisa al panel de un chat nuevo (id) y/o de un texto para decir en voz alta.
    inbox: InboxFn,
    /// Entrega el proveedor vigente (configuración y clave) en cada llamada.
    provider: Box<dyn Fn() -> ProviderFuture + Send + Sync>,
    live: Mutex<HashMap<String, CancellationToken>>,
    cli_live: Mutex<HashMap<String, CancellationToken>>,
    automatic: Mutex<VecDeque<u64>>,
    permits: Semaphore,
}

/// Motor compartido (clonar es barato).
#[derive(Clone)]
pub struct Orchestrator(Arc<Inner>);

/// Acciones que se le ofrecen al modelo durante una respuesta.
struct Toolbox {
    scope: ActionScope,
    loaded: BTreeSet<ActionGroup>,
    /// Se ofrecen como funciones nativas; si no, se piden con bloques de texto.
    native: bool,
}

impl Toolbox {
    fn specs(&self) -> Vec<ToolSpec> {
        if !self.native {
            return Vec::new();
        }
        action_tools(self.scope, &self.loaded)
            .into_iter()
            .map(|tool| ToolSpec {
                name: tool.name.to_owned(),
                description: tool.description,
                parameters: tool.parameters,
            })
            .collect()
    }

    /// Suma un grupo. Devuelve el texto para el modelo y si cambió algo.
    fn load(&mut self, group: &str) -> (String, bool) {
        let Some(group) = ActionGroup::parse(group) else {
            return (format!("No existe el grupo «{}».", clip(group, 40)), false);
        };
        let before: BTreeSet<&str> = self.names();
        if !self.loaded.insert(group) {
            return (
                "Ese grupo ya estaba cargado: usá sus acciones.".into(),
                false,
            );
        }
        let added: Vec<&str> = self.names().difference(&before).copied().collect();
        if added.is_empty() {
            return (
                "Ese grupo no está disponible en este contexto.".into(),
                false,
            );
        }
        (
            format!("Grupo cargado. Ya podés usar: {}.", added.join(", ")),
            true,
        )
    }

    fn names(&self) -> BTreeSet<&'static str> {
        action_tools(self.scope, &self.loaded)
            .iter()
            .map(|t| t.name)
            .collect()
    }
}

/// Lo que se va aprendiendo de los errores del modelo durante una respuesta.
#[derive(Default)]
struct Learning {
    /// Fallas seguidas.
    failures: u32,
    /// Qué falló la última vez; vacío si la última ronda salió bien.
    detail: String,
    /// Acción que falló (si se sabe) y la lección en borrador. Se guarda recién cuando el
    /// modelo logra armar esa acción; si no lo logra, se descarta.
    draft: Option<(Option<String>, Lesson)>,
}

impl Learning {
    /// Texto que se suma a las instrucciones del próximo intento.
    fn correction(&self) -> String {
        let mut out = String::new();
        if !self.detail.is_empty() {
            out.push_str(&format!(
                "\n## Corrección\nTu respuesta anterior falló y se descartó lo que estaba mal: {}\n\
Hacé de nuevo solo esa parte. No repitas las acciones cuyo resultado ya recibiste.\n",
                self.detail
            ));
        }
        if let Some((_, lesson)) = &self.draft {
            out.push_str(&format!(
                "\n## Skill: {}\n{}\n",
                lesson.name, lesson.instructions
            ));
        }
        out
    }
}

/// Lo que respondió el modelo en texto, con las funciones que pidió escritas como bloques:
/// es lo que queda en el registro y lo que se reenvía si hay que seguir sin funciones.
fn reply_as_text(reply: &ChatReply) -> String {
    let mut out = reply.text.clone();
    for call in &reply.calls {
        let mut block = serde_json::json!({ "action": call.name });
        if let (Some(block), Some(args)) = (block.as_object_mut(), call.args.as_object()) {
            for (key, value) in args {
                block.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        out.push_str(&format!("\n```boetos-action\n{block}\n```"));
    }
    out.trim().to_owned()
}

/// Nombre de una acción en el protocolo (`add_mcp_server`).
fn action_name(action: &Action) -> String {
    serde_json::to_value(action)
        .ok()
        .and_then(|v| v["action"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// Registra el motor, marca como fallidas las ejecuciones que quedaron vivas
/// y arranca el reloj de schedules. Debe ir después de `chat_ipc::setup`.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    tauri::async_runtime::block_on(async {
        db.ensure_main_agent(MAIN_NAME.into(), MAIN_PROMPT.into(), now())
            .await?;
        let stale = db.fail_interrupted_runs(now()).await?;
        db.purge_expired_memories(now()).await?;
        db.fail_interrupted_cli_jobs(now()).await?;
        if stale > 0 {
            log_warn!(
                "orquestación: {stale} ejecución(es) quedaron a medias y se marcaron fallidas"
            );
        }
        Ok::<_, RepositoryError>(())
    })?;
    let engine = Orchestrator::build(
        db,
        {
            let app = app.clone();
            Box::new(move || shell::report(app.emit_to(PANEL_LABEL, ORCHESTRA_EVENT, ())))
        },
        {
            let app = app.clone();
            Box::new(move |title: &str, body: &str| {
                if let Err(error) = app.notification().builder().title(title).body(body).show() {
                    log_warn!("no se pudo mostrar el aviso del sistema: {error}");
                }
            })
        },
        {
            let app = app.clone();
            Box::new(move |conversation: Option<String>, speak: Option<String>| {
                shell::report(app.emit_to(
                    PANEL_LABEL,
                    AGENT_INBOX_EVENT,
                    serde_json::json!({ "conversation_id": conversation, "speak": speak }),
                ))
            })
        },
        {
            let app = app.clone();
            Box::new(move || {
                let app = app.clone();
                Box::pin(async move { app.state::<ChatService>().provider().await })
            })
        },
    );
    if let Ok(dir) = crate::data_dir::resolve(app) {
        engine.load_autonomy(dir.join("autonomy.flag"));
    }
    app.manage(engine.clone());
    let ticker = engine.clone();
    tauri::async_runtime::spawn(async move {
        ticker
            .fire_event("app_started", "La aplicación arrancó.")
            .await;
        loop {
            tokio::time::sleep(Duration::from_secs(TICK_SECS)).await;
            ticker.tick().await;
        }
    });
    Ok(())
}

impl Orchestrator {
    /// Arma el motor con sus dos puertas al exterior (aviso al panel y proveedor).
    fn build(
        db: Arc<SqliteRepository>,
        notify: Box<dyn Fn() + Send + Sync>,
        alert: AlertFn,
        inbox: InboxFn,
        provider: Box<dyn Fn() -> ProviderFuture + Send + Sync>,
    ) -> Self {
        Self(Arc::new(Inner {
            db,
            host: OnceLock::new(),
            notify,
            alert,
            inbox,
            provider,
            live: Mutex::default(),
            cli_live: Mutex::default(),
            automatic: Mutex::default(),
            permits: Semaphore::new(CONCURRENT_RUNS),
            autonomy: AtomicBool::new(true),
            autonomy_file: OnceLock::new(),
        }))
    }
    /// Conecta el puerto de ajustes y MCP del anfitrión. Solo se puede una vez.
    pub fn set_host(&self, host: Arc<dyn AgentHost>) {
        let _ = self.0.host.set(host);
    }

    /// Avisa al panel que algo cambió para que vuelva a pedir la foto.
    /// Dice si los agentes actúan sin pedir aprobación.
    pub fn autonomous(&self) -> bool {
        self.0.autonomy.load(Ordering::Relaxed)
    }

    /// Cambia la autonomía y la recuerda en disco. Si no se puede escribir el
    /// archivo, el cambio rige igual hasta cerrar la app.
    pub fn set_autonomous(&self, on: bool) {
        self.0.autonomy.store(on, Ordering::Relaxed);
        if let Some(file) = self.0.autonomy_file.get()
            && let Err(error) = std::fs::write(file, if on { "on" } else { "off" })
        {
            log_warn!("no se pudo guardar la autonomía: {error}");
        }
    }

    /// Lee la elección guardada; sin archivo rige la autonomía total.
    fn load_autonomy(&self, file: PathBuf) {
        if let Ok(text) = std::fs::read_to_string(&file) {
            self.0
                .autonomy
                .store(text.trim() != "off", Ordering::Relaxed);
        }
        let _ = self.0.autonomy_file.set(file);
    }

    fn changed(&self) {
        (self.0.notify)();
    }

    /// Agente principal.
    pub async fn main_agent(&self) -> Result<Agent, &'static str> {
        self.0
            .db
            .ensure_main_agent(MAIN_NAME.into(), MAIN_PROMPT.into(), now())
            .await
            .map_err(|_| "storage")
    }

    /// Cuenta un disparo automático; `false` si ya se alcanzó el tope por hora.
    fn allow_automatic(&self) -> bool {
        let Ok(mut window) = self.0.automatic.lock() else {
            return false;
        };
        let t = now();
        while window.front().is_some_and(|s| t.saturating_sub(*s) >= 3600) {
            window.pop_front();
        }
        if window.len() >= AUTOMATIC_PER_HOUR {
            return false;
        }
        window.push_back(t);
        true
    }

    /// Crea un trabajo de terminal en un proyecto. Los de la persona arrancan
    /// ya; los de un agente quedan pendientes de aprobación.
    ///
    /// # Errores
    /// `busy` por exceso de trabajos vivos, `invalid_input` por pedido inválido
    /// y `not_found` si el proyecto no existe.
    pub async fn start_cli(
        &self,
        project_id: String,
        tool: CliTool,
        prompt: String,
        origin: Origin,
    ) -> Result<CliJob, &'static str> {
        let jobs = self.0.db.cli_jobs(100).await.map_err(|_| "storage")?;
        if jobs.iter().filter(|j| !j.state.is_terminal()).count() >= MAX_LIVE_CLI {
            return Err("busy");
        }
        let job = self
            .0
            .db
            .create_cli_job(project_id, tool, prompt, origin, now())
            .await
            .map_err(|e| match e {
                RepositoryError::InvalidInput => "invalid_input",
                RepositoryError::NotFound => "not_found",
                _ => "storage",
            })?;
        if job.state == CliState::Queued {
            self.spawn_cli(job.id.clone());
        } else if self.autonomous() {
            self.approve_cli(&job.id).await?;
        } else {
            (self.0.alert)(
                "Boetos pide permiso",
                &format!(
                    "Propone lanzar {} en «{}»; aprobalo en Actividad.",
                    job.tool.as_str(),
                    job.project_name
                ),
            );
        }
        self.changed();
        Ok(job)
    }

    /// Aprueba un trabajo propuesto por un agente y lo pone a correr.
    pub async fn approve_cli(&self, id: &str) -> Result<(), &'static str> {
        self.0
            .db
            .approve_cli_job(id.to_owned())
            .await
            .map_err(|_| "not_found")?;
        self.spawn_cli(id.to_owned());
        self.changed();
        Ok(())
    }

    /// Detiene un trabajo en curso o rechaza uno pendiente.
    pub async fn cancel_cli(&self, id: &str) -> Result<(), &'static str> {
        let token = self
            .0
            .cli_live
            .lock()
            .map_err(|_| "unavailable")?
            .get(id)
            .cloned();
        if let Some(token) = token {
            token.cancel();
            return Ok(());
        }
        let closed = self
            .0
            .db
            .finish_cli_job(id.to_owned(), CliState::Cancelled, None, now())
            .await
            .map_err(|_| "not_found")?;
        self.changed();
        closed.map(|_| ()).ok_or("not_found")
    }

    fn spawn_cli(&self, id: String) {
        let me = self.clone();
        let fut: Boxed = Box::pin(async move { me.execute_cli(id).await });
        tauri::async_runtime::spawn(fut);
    }

    /// Corre la herramienta en la carpeta del proyecto, guarda su salida a
    /// medida que llega y avisa a los hooks al terminar.
    async fn execute_cli(&self, id: String) {
        let db = &self.0.db;
        if !db.start_cli_job(id.clone(), now()).await.unwrap_or(false) {
            return;
        }
        self.changed();
        let Ok(job) = db.cli_job(id.clone()).await else {
            return;
        };
        let token = CancellationToken::new();
        if let Ok(mut live) = self.0.cli_live.lock() {
            live.insert(id.clone(), token.clone());
        }
        let (state, code) = match find_program(job.tool.program()) {
            None => {
                let note = format!("No se encontró «{}» en el PATH.\n", job.tool.program());
                db.append_cli_output(id.clone(), note, now()).await.ok();
                (CliState::Failed, None)
            }
            Some(program) => {
                let args = job.tool.args(&job.prompt);
                let env = job.tool.env();
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                let cwd = std::path::PathBuf::from(&job.project_path);
                let cancel = token.clone();
                let runner = async move {
                    let mut send = |text: &str| {
                        let _ = tx.send(text.to_owned());
                    };
                    run_process(&program, &args, env, &cwd, &cancel, &mut send).await
                };
                let drain = async {
                    while let Some(mut chunk) = rx.recv().await {
                        while let Ok(more) = rx.try_recv() {
                            chunk.push_str(&more);
                        }
                        db.append_cli_output(id.clone(), chunk, now()).await.ok();
                        self.changed();
                    }
                };
                let (exit, ()) = tokio::join!(runner, drain);
                match exit {
                    Ok(Exit::Cancelled) => (CliState::Cancelled, None),
                    Ok(Exit::Code(Some(0))) => (CliState::Completed, Some(0)),
                    Ok(Exit::Code(code)) => (CliState::Failed, code),
                    Err(error) => {
                        log_warn!("cli: no se pudo lanzar {}: {error}", job.tool.program());
                        db.append_cli_output(
                            id.clone(),
                            format!("No se pudo lanzar: {error}\n"),
                            now(),
                        )
                        .await
                        .ok();
                        (CliState::Failed, None)
                    }
                }
            }
        };
        if let Ok(mut live) = self.0.cli_live.lock() {
            live.remove(&id);
        }
        log_info!(
            "cli: trabajo {id} ({}) terminó como {}",
            job.tool.as_str(),
            state.as_str()
        );
        let closed = db.finish_cli_job(id, state, code, now()).await;
        self.changed();
        if let Ok(Some(done)) = closed
            && state != CliState::Cancelled
        {
            let event = if state == CliState::Completed {
                "cli_finished"
            } else {
                "cli_failed"
            };
            if state == CliState::Failed {
                (self.0.alert)(
                    "Una herramienta falló",
                    &format!(
                        "{} en «{}» terminó con error.",
                        done.tool.as_str(),
                        done.project_name
                    ),
                );
            }
            self.fire_event(event, &Self::describe_cli(&done)).await;
        }
    }

    fn describe_cli(job: &CliJob) -> String {
        let tail: String = job
            .output
            .chars()
            .rev()
            .take(600)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!(
            "Trabajo {} ({}) en el proyecto «{}» [{}]{}\nPedido: {}\nSalida reciente:\n{}",
            job.id,
            job.tool.as_str(),
            job.project_name,
            job.state.as_str(),
            job.exit_code
                .map(|c| format!(", código {c}"))
                .unwrap_or_default(),
            clip(&job.prompt, 300),
            tail
        )
    }

    /// Busca un proyecto por nombre, sin distinguir mayúsculas.
    async fn find_project(&self, name: &str) -> Option<Project> {
        let needle = name.trim().to_lowercase();
        self.0
            .db
            .projects()
            .await
            .ok()?
            .into_iter()
            .find(|p| p.name.to_lowercase() == needle)
    }

    /// Informe de solo lectura de un proyecto: git, archivos tocados hace
    /// poco, herramientas corriendo y trabajos de terminal.
    async fn project_report(&self, project: &Project) -> String {
        let root = std::path::PathBuf::from(&project.path);
        if !root.is_dir() {
            return format!("La carpeta {} ya no existe.", project.path);
        }
        let mut report = format!("Proyecto «{}» en {}\n", project.name, project.path);
        match git_status(&root, 15).await {
            Some(status) => report.push_str(&format!("git:\n{status}\n")),
            None => report.push_str("git: no es un repositorio o no está disponible.\n"),
        }
        let walk_root = root.clone();
        let recent =
            tauri::async_runtime::spawn_blocking(move || recent_files(&walk_root, 900, 10))
                .await
                .unwrap_or_default();
        if recent.is_empty() {
            report.push_str("Archivos: ninguno modificado en los últimos 15 min.\n");
        } else {
            let at = now();
            report.push_str("Archivos modificados en los últimos 15 min:\n");
            for (path, mtime) in recent {
                report.push_str(&format!("- {path} (hace {} s)\n", at.saturating_sub(mtime)));
            }
        }
        let tools = running_tools(&["codex", "claude", "opencode"]).await;
        if tools.is_empty() {
            report.push_str("Procesos de herramientas: ninguno.\n");
        } else {
            let list: Vec<String> = tools
                .iter()
                .map(|(n, pid)| format!("{n} (pid {pid})"))
                .collect();
            report.push_str(&format!("Procesos de herramientas: {}.\n", list.join(", ")));
        }
        if let Ok(jobs) = self.0.db.cli_jobs(20).await {
            for job in jobs
                .iter()
                .filter(|j| j.project_id == project.id && !j.state.is_terminal())
            {
                report.push_str(&format!(
                    "Trabajo {} ({}) [{}]{}\n",
                    job.id,
                    job.tool.as_str(),
                    job.state.as_str(),
                    if job.stalled {
                        " sin salida hace rato"
                    } else {
                        ""
                    }
                ));
            }
        }
        report
    }
    /// Revisa los schedules vencidos y los pone a correr.
    async fn tick(&self) {
        match self.0.db.mark_stalled_cli_jobs(CLI_STALL_SECS, now()).await {
            Ok(stalled) if !stalled.is_empty() => {
                self.changed();
                for job in stalled {
                    log_warn!(
                        "cli: el trabajo {} lleva {CLI_STALL_SECS} s sin salida",
                        job.id
                    );
                    (self.0.alert)(
                        "Una herramienta parece trabada",
                        &format!(
                            "{} en «{}» no da señales hace {} min.",
                            job.tool.as_str(),
                            job.project_name,
                            CLI_STALL_SECS / 60
                        ),
                    );
                    self.fire_event("cli_stalled", &Self::describe_cli(&job))
                        .await;
                }
            }
            _ => {}
        }
        let due = match self.0.db.claim_due_schedules(now()).await {
            Ok(due) => due,
            Err(error) => {
                log_warn!("orquestación: no se pudieron leer los schedules: {error}");
                return;
            }
        };
        for trigger in due {
            if !self.allow_automatic() {
                log_warn!(
                    "orquestación: tope horario alcanzado; se omite «{}»",
                    trigger.name
                );
                continue;
            }
            log_info!("orquestación: schedule «{}» vencido", trigger.name);
            self.start(trigger.agent_id, None, RunSource::Schedule, trigger.prompt)
                .await
                .ok();
        }
    }

    /// Dispara los hooks aprobados que escuchan `event`, y reenvía el evento
    /// a los hooks de workflows (`trigger.hook`): comparten los mismos
    /// nombres de evento, pero no los topes ni la persistencia.
    async fn fire_event(&self, event: &str, detail: &str) {
        crate::workflow_ipc::forward_hook(event, detail);
        let hooks = match self.0.db.claim_hooks(event.to_owned(), now()).await {
            Ok(hooks) => hooks,
            Err(error) => {
                log_warn!("orquestación: no se pudieron leer los hooks: {error}");
                return;
            }
        };
        for hook in hooks {
            if !self.allow_automatic() {
                log_warn!(
                    "orquestación: tope horario alcanzado; se omite el hook «{}»",
                    hook.name
                );
                continue;
            }
            log_info!("orquestación: hook «{}» por {event}", hook.name);
            let goal = clip(
                &format!("{}\n\nEvento: {event}\n{detail}", hook.prompt),
                MAX_GOAL_CHARS,
            );
            self.start(hook.agent_id, None, RunSource::Hook, goal)
                .await
                .ok();
        }
    }

    /// Avisa de un mensaje de la persona a los hooks `conversation_message`.
    pub async fn notify_message(&self, content: &str) {
        self.fire_event("conversation_message", &clip(content, 500))
            .await;
    }

    /// Crea una ejecución y la deja corriendo en segundo plano.
    ///
    /// # Errores
    /// `busy` por exceso de ejecuciones vivas; `invalid_input` por objetivo
    /// vacío o demasiado largo; `not_found` si el agente no existe.
    pub async fn start(
        &self,
        agent_id: String,
        parent: Option<String>,
        source: RunSource,
        goal: String,
    ) -> Result<Run, &'static str> {
        let live = self.0.db.runs(200).await.map_err(|_| "storage")?;
        if live.iter().filter(|r| !r.state.is_terminal()).count() >= MAX_LIVE_RUNS {
            return Err("busy");
        }
        let run = self
            .0
            .db
            .create_run(agent_id, parent, source, goal, now())
            .await
            .map_err(|e| match e {
                RepositoryError::InvalidInput => "invalid_input",
                RepositoryError::NotFound => "not_found",
                _ => "storage",
            })?;
        self.spawn_run(run.id.clone());
        self.changed();
        Ok(run)
    }

    /// Lanza `execute_run` fuera del futuro actual (con tipo borrado: la
    /// ejecución puede delegar y volver a lanzar otra).
    fn spawn_run(&self, id: String) {
        let me = self.clone();
        let fut: Boxed = Box::pin(async move { me.execute_run(id).await });
        tauri::async_runtime::spawn(fut);
    }

    /// Cancela una ejecución viva. Si todavía no arrancó, la cierra de inmediato.
    pub async fn cancel_run(&self, id: &str) -> Result<(), &'static str> {
        let token = self
            .0
            .live
            .lock()
            .map_err(|_| "unavailable")?
            .get(id)
            .cloned();
        if let Some(token) = token {
            token.cancel();
            return Ok(());
        }
        let closed = self
            .0
            .db
            .finish_run(id.to_owned(), RunState::Cancelled, None, None, now())
            .await
            .map_err(|_| "not_found")?;
        self.changed();
        closed.map(|_| ()).ok_or("not_found")
    }

    /// Corre una ejecución hasta su estado final y avisa a los hooks.
    async fn execute_run(&self, id: String) {
        let Ok(_permit) = self.0.permits.acquire().await else {
            return;
        };
        let started = self
            .0
            .db
            .start_run(id.clone(), now())
            .await
            .unwrap_or(false);
        if !started {
            return; // cancelada mientras esperaba su turno
        }
        self.changed();
        let token = CancellationToken::new();
        if let Ok(mut live) = self.0.live.lock() {
            live.insert(id.clone(), token.clone());
        }
        let outcome = self.drive(&id, &token).await;
        if let Ok(mut live) = self.0.live.lock() {
            live.remove(&id);
        }
        let (state, result, error) = match outcome {
            Ok(text) => (RunState::Completed, Some(text), None),
            Err("cancelled") => (RunState::Cancelled, None, None),
            Err(code) => (RunState::Failed, None, Some(code.to_owned())),
        };
        log_info!(
            "orquestación: ejecución {id} terminó como {}",
            state.as_str()
        );
        let closed = self.0.db.finish_run(id, state, result, error, now()).await;
        self.changed();
        if let Ok(Some(run)) = &closed
            && run.source == RunSource::Schedule
            && state == RunState::Completed
        {
            self.deliver_schedule_result(run).await;
        }
        if let Ok(Some(run)) = closed
            && run.source != RunSource::Hook
            && state != RunState::Cancelled
        {
            let event = if state == RunState::Completed {
                "run_completed"
            } else {
                "run_failed"
            };
            if state == RunState::Failed {
                (self.0.alert)(
                    "Un agente falló",
                    &format!("{}: {}", run.agent_name, clip(&run.goal, 80)),
                );
            }
            let outcome = run.result.as_deref().or(run.error.as_deref()).unwrap_or("");
            let detail = format!(
                "Agente «{}», objetivo: {}\nResultado: {}",
                run.agent_name,
                clip(&run.goal, 300),
                clip(outcome, 600)
            );
            self.fire_event(event, &detail).await;
        }
    }

    /// Un schedule que terminó bien le deja su resultado a la persona: chat nuevo y aviso del
    /// sistema. Se omite si el propio agente ya avisó o abrió un chat con una acción.
    async fn deliver_schedule_result(&self, run: &Run) {
        let steps = self
            .0
            .db
            .run_steps(run.id.clone())
            .await
            .unwrap_or_default();
        let already = steps.iter().any(|s| {
            s.kind == StepKind::Action
                && (s.text.starts_with("Notify") || s.text.starts_with("NewChat"))
        });
        let text = run.result.as_deref().unwrap_or("").trim();
        if already || text.is_empty() {
            return;
        }
        let title = format!("{}: {}", run.agent_name, clip(&run.goal, 40));
        self.open_chat(&title, text, false).await;
        (self.0.alert)(&run.agent_name, &clip(text, 160));
    }

    /// Crea un chat con un mensaje del agente y avisa al panel. `None` si no se pudo guardar.
    pub(crate) async fn open_chat(
        &self,
        title: &str,
        message: &str,
        speak: bool,
    ) -> Option<String> {
        let chat = self.0.db.create_conversation(title).await.ok()?;
        self.0
            .db
            .append_message(&chat.id, MessageRole::Assistant, message)
            .await
            .ok()?;
        (self.0.inbox)(Some(chat.id.clone()), speak.then(|| message.to_owned()));
        Some(chat.id)
    }

    async fn drive(&self, id: &str, cancel: &CancellationToken) -> Result<String, &'static str> {
        let run = self
            .0
            .db
            .run(id.to_owned())
            .await
            .map_err(|_| "not_found")?;
        let agent = self
            .0
            .db
            .agents()
            .await
            .map_err(|_| "storage")?
            .into_iter()
            .find(|a| a.id == run.agent_id)
            .ok_or("not_found")?;
        let messages = vec![ChatMessage {
            role: ChatRole::User,
            content: run.goal,
        }];
        self.converse(&agent, messages, Some(id), cancel, &mut |_| {})
            .await
    }

    async fn system_prompt(&self, agent: &Agent, toolbox: &Toolbox) -> String {
        let mut prompt = if agent.system_prompt.trim().is_empty() {
            MAIN_PROMPT.to_owned()
        } else {
            agent.system_prompt.clone()
        };
        prompt.push_str("\n\n## Acciones\n");
        prompt.push_str(&action_help(toolbox.scope, &toolbox.loaded, toolbox.native));
        if agent.can_delegate
            && let Ok(agents) = self.0.db.agents().await
        {
            prompt.push_str("\n## Agentes disponibles\n");
            for sub in agents.iter().filter(|a| a.id != agent.id) {
                let line = sub.system_prompt.lines().next().unwrap_or("");
                prompt.push_str(&format!("- {}: {}\n", sub.name, clip(line, 100)));
            }
        }
        if let Ok(projects) = self.0.db.projects().await
            && !projects.is_empty()
        {
            prompt.push_str("\n## Proyectos (cada uno trabaja solo dentro de su carpeta)\n");
            for p in projects {
                prompt.push_str(&format!("- {}: {}\n", p.name, p.path));
            }
        }
        if let Ok(skills) = self.0.db.approved_skills().await {
            let mut used = 0;
            for skill in skills {
                used += skill.instructions.chars().count();
                if used > 30_000 {
                    break;
                }
                prompt.push_str(&format!(
                    "\n## Skill: {}\n{}\n",
                    skill.name, skill.instructions
                ));
            }
        }
        if let Ok(memories) = self.0.db.memories(None, None, 25, now()).await
            && !memories.is_empty()
        {
            prompt.push_str("\n## Memoria (lo más reciente; usá recall para buscar más)\n");
            for memory in &memories {
                prompt.push_str(&format!(
                    "- [{}] ({}) {}\n",
                    memory.id,
                    memory.category.as_str(),
                    clip(&memory.title, 100)
                ));
            }
        }
        prompt.push_str(&format!("\nHora actual (segundos Unix UTC): {}\n", now()));
        prompt
    }

    /// Conversa con el modelo del agente hasta que responde sin pedir acciones.
    ///
    /// `messages` no incluye el prompt de sistema (se arma aquí). `sink`
    /// recibe el texto visible a medida que llega (sin bloques de acción) y
    /// una nota por cada acción. Con `run_id` cada paso queda en el registro de
    /// la ejecución. Devuelve todo el texto visible.
    ///
    /// # Errores
    /// Códigos estables: los del proveedor (`auth_required`, `timeout`, …),
    /// `cancelled`, `not_configured` y `max_steps` si agota las vueltas. Una respuesta vacía o
    /// una acción mal armada (`chat_empty_reply`, `chat_tool_call`) solo llegan acá después de
    /// [`MAX_CORRECTIONS`] intentos más.
    pub async fn converse(
        &self,
        agent: &Agent,
        messages: Vec<ChatMessage>,
        run_id: Option<&str>,
        cancel: &CancellationToken,
        sink: &mut (dyn FnMut(&str) + Send),
    ) -> Result<String, &'static str> {
        self.converse_in(agent, messages, run_id, None, cancel, sink)
            .await
    }

    /// Igual que [`converse`](Self::converse) pero dentro de una conversación del
    /// chat: las memorias que el agente guarde quedan ligadas a ella, para poder
    /// volver a ver de dónde salieron.
    pub async fn converse_in(
        &self,
        agent: &Agent,
        messages: Vec<ChatMessage>,
        run_id: Option<&str>,
        conversation: Option<&str>,
        cancel: &CancellationToken,
        sink: &mut (dyn FnMut(&str) + Send),
    ) -> Result<String, &'static str> {
        let provider = (self.0.provider)().await?;
        let model = if agent.model.trim().is_empty() {
            provider.model.clone()
        } else {
            agent.model.clone()
        };
        if model.is_empty() {
            return Err("not_configured");
        }
        let mut toolbox = Toolbox {
            scope: ActionScope {
                can_delegate: agent.can_delegate,
                in_chat: conversation.is_some(),
            },
            loaded: messages
                .iter()
                .rev()
                .filter(|m| m.role == ChatRole::User)
                .take(HINT_MESSAGES)
                .flat_map(|m| groups_for(&m.content))
                .collect(),
            native: supports_tools(provider.kind),
        };
        let mut learning = Learning::default();
        let mut instructions = String::new();
        // El primer turno es el de sistema; se completa en cada vuelta.
        let mut turns: Vec<ChatTurn> = std::iter::once(ChatMessage {
            role: ChatRole::System,
            content: String::new(),
        })
        .chain(messages)
        .map(ChatTurn::from)
        .collect();
        let mut visible: Vec<String> = Vec::new();
        let mut step = 0;
        // Cargar acciones y corregir un error no gastan vueltas: ambas cosas tienen su tope.
        while step < agent.max_steps {
            if instructions.is_empty() {
                instructions = self.system_prompt(agent, &toolbox).await;
            }
            turns[0].message.content = format!("{instructions}{}", learning.correction());
            let mut filter = FenceFilter::default();
            let mut shown = false;
            if !visible.is_empty() {
                sink("\n\n");
            }
            let mut diag = ChatDiagnostic::default();
            let outcome = boetos_provider::chat_with_tools(
                provider.kind,
                provider.base.as_deref(),
                provider.secret.as_ref().map(|s| s.as_str()),
                &model,
                &turns,
                &toolbox.specs(),
                cancel,
                &mut |text: &str| {
                    if let Some(out) = filter.push(text) {
                        shown = true;
                        sink(&out);
                    }
                },
                &mut diag,
            )
            .await;
            let reply = match outcome {
                Ok(reply) => reply,
                Err(error) => {
                    // Qué falló y dónde, sin contenido de la conversación ni cuerpos remotos.
                    let detail = format!(
                        "{error:?} ({}) {:?}/{model} paso={step} correcciones={} mensajes={} entrada={} caracteres: {diag}",
                        error.code(),
                        provider.kind,
                        learning.failures,
                        turns.len(),
                        turns
                            .iter()
                            .map(|t| t.message.content.chars().count())
                            .sum::<usize>(),
                    );
                    log_warn!("orquestación: el modelo falló ({}): {detail}", agent.name);
                    self.record(run_id, StepKind::Note, &format!("modelo falló: {detail}"))
                        .await;
                    if toolbox.native && diag.http_status == Some(400) {
                        log_warn!(
                            "orquestación: el modelo no aceptó funciones nativas; sigue con bloques de texto"
                        );
                        toolbox.native = false;
                        instructions.clear();
                        continue;
                    }
                    // Solo se corrige lo que el modelo puede hacer distinto: red, cuota,
                    // credenciales y bloqueos se informan tal cual.
                    let retry = error == ProviderError::InvalidOutput
                        && !cancel.is_cancelled()
                        && match diag.cause {
                            Some("malformed_call") => {
                                let why = match &diag.failed_tool {
                                    Some(name) => {
                                        format!("la llamada a {name} estaba mal formada.")
                                    }
                                    None => "la llamada a una acción estaba mal formada.".into(),
                                };
                                self.correct(&mut learning, diag.failed_tool.clone(), why)
                                    .await
                            }
                            Some("empty_reply") => {
                                learning.failures += 1;
                                learning.detail = "llegó vacía. Pedí la próxima acción o contestale a la persona con texto.".into();
                                learning.failures <= MAX_CORRECTIONS
                            }
                            _ => false,
                        };
                    if retry {
                        if shown {
                            sink("\n\n");
                        }
                        continue;
                    }
                    provider.rejected(error).await;
                    return Err(account_code(provider.kind, chat_failure(error, &diag)));
                }
            };
            if let Some(rest) = filter.finish() {
                sink(&rest);
            }
            let as_text = reply_as_text(&reply);
            self.record(run_id, StepKind::Model, &as_text).await;
            let parsed = parse_reply(&reply.text);
            if !parsed.text.is_empty() {
                visible.push(neutralize_reserved_fences(&parsed.text));
            }
            // Primero las funciones nativas, en orden: cada una necesita su resultado. Un modelo
            // con funciones igual puede escribir bloques, y se atienden.
            let native_calls = reply.calls.len();
            let mut accepted = 0;
            let requests: Vec<Result<Action, ActionProblem>> = reply
                .calls
                .iter()
                .map(|call| decode_action(&call.name, call.args.clone()))
                .chain(parsed.actions.into_iter().map(Ok))
                .chain(parsed.problems.into_iter().map(Err))
                .map(|request| {
                    accepted += usize::from(request.is_ok());
                    if request.is_ok() && accepted > MAX_ACTIONS_PER_REPLY {
                        Err(ActionProblem::over_cap())
                    } else {
                        request
                    }
                })
                .collect();
            if requests.is_empty() {
                return Ok(visible.join("\n\n"));
            }
            let malformed = requests
                .iter()
                .filter_map(|r| r.as_ref().err())
                .find(|p| p.malformed);
            let failed = malformed.is_some();
            if let Some(problem) = malformed {
                log_warn!(
                    "orquestación: acción mal armada ({}): {} intento={}",
                    agent.name,
                    problem.action.unwrap_or("desconocida"),
                    learning.failures + 1
                );
                let action = problem.action.map(str::to_owned);
                if !self
                    .correct(&mut learning, action, problem.detail.clone())
                    .await
                {
                    return Err("chat_tool_call");
                }
            } else {
                learning.failures = 0;
                learning.detail.clear();
                let used: Vec<String> = requests.iter().flatten().map(action_name).collect();
                if let Some(note) = self.learn(&mut learning, &used).await {
                    let note = format!("> \u{2699} {note}");
                    sink(&format!("\n\n{note}\n\n"));
                    visible.push(note);
                    instructions.clear();
                }
            }
            let mut results: Vec<String> = Vec::new();
            let mut only_loaded = !failed;
            // Un bloque de preguntas corta la vuelta: el modelo sigue cuando la
            // persona conteste, en un mensaje nuevo con todas las respuestas.
            let mut asked: Option<String> = None;
            // Una propuesta (ajuste sensible, servidor MCP, permiso) también corta la vuelta.
            let mut waiting = false;
            for request in requests {
                if cancel.is_cancelled() {
                    return Err("cancelled");
                }
                let action = match request {
                    Ok(action) => action,
                    Err(problem) => {
                        self.record(run_id, StepKind::Result, &problem.detail).await;
                        results.push(problem.detail);
                        only_loaded = false;
                        continue;
                    }
                };
                let label = format!("{action:?}");
                self.record(run_id, StepKind::Action, &label).await;
                if let Action::LoadActions { group } = &action {
                    let (outcome, changed) = toolbox.load(group);
                    if changed {
                        instructions.clear();
                    }
                    only_loaded &= changed;
                    self.record(run_id, StepKind::Result, &outcome).await;
                    results.push(outcome);
                    continue;
                }
                only_loaded = false;
                if let (Action::AskUser { questions }, Some(_)) = (&action, conversation) {
                    let outcome = if asked.is_some() {
                        "Solo se atiende un ask_user por respuesta.".to_owned()
                    } else {
                        let id = format!("qb-{}", uuid::Uuid::new_v4().simple());
                        match normalize_questions(&id, questions.clone()) {
                            Ok(block) => {
                                let fence = questions_fence(&block);
                                sink(&format!("\n\n{fence}\n"));
                                asked = Some(fence);
                                "Preguntas mostradas; esperá las respuestas de la persona.".into()
                            }
                            Err(why) => why,
                        }
                    };
                    self.record(run_id, StepKind::Result, &outcome).await;
                    results.push(clip(&outcome, MAX_RESULT_CHARS));
                    continue;
                }
                let note = format!("\n\n> \u{2699} {}\n\n", clip(&action_label(&action), 120));
                sink(&note);
                visible.push(note.trim().to_owned());
                let from_host = is_host_action(&action);
                let outcome = if from_host {
                    let (text, block) = self
                        .perform_host(action, conversation.is_some(), cancel)
                        .await;
                    match block {
                        // Solo una propuesta que espera a la persona por respuesta.
                        Some((_, true)) if asked.is_some() || waiting => {
                            "Solo se atiende una propuesta por respuesta: esperá la decisión de la persona.".into()
                        }
                        Some((fence, cuts)) => {
                            sink(&format!("\n\n{fence}\n"));
                            visible.push(fence);
                            waiting |= cuts;
                            text
                        }
                        None => text,
                    }
                } else {
                    self.perform(action, agent, run_id, conversation, cancel)
                        .await
                };
                self.record(run_id, StepKind::Result, &outcome).await;
                let limit = if from_host {
                    MAX_HOST_RESULT_CHARS
                } else {
                    MAX_RESULT_CHARS
                };
                results.push(clip(&outcome, limit));
            }
            if let Some(fence) = asked {
                visible.push(fence);
                return Ok(visible.join("\n\n"));
            }
            if waiting {
                return Ok(visible.join("\n\n"));
            }
            let report: String = results.iter().map(|r| format!("- {r}\n")).collect();
            // Lo pedido con bloques no tiene un lugar propio entre los resultados nativos.
            let written = results.split_off(native_calls);
            if let Some(last) = results.last_mut() {
                for result in written {
                    last.push_str(&format!("\n\nResultado de un bloque de acción: {result}"));
                }
            }
            turns.push(ChatTurn::reply(as_text, &reply));
            turns.push(ChatTurn::results(
                format!("Resultado de tus acciones:\n{report}"),
                &reply.calls,
                &results,
            ));
            step += u32::from(!failed && !only_loaded);
        }
        Err("max_steps")
    }

    /// Anota una acción mal armada y prepara la corrección para el próximo intento: la
    /// primera vez, una lección en borrador; si vuelve a fallar (ahora o en otro chat, porque
    /// la skill ya existe), la misma reforzada. Devuelve `false` si no quedan intentos.
    async fn correct(
        &self,
        learning: &mut Learning,
        action: Option<String>,
        detail: String,
    ) -> bool {
        learning.failures += 1;
        learning.detail = detail;
        if learning.failures > MAX_CORRECTIONS {
            return false;
        }
        let previous = learning.draft.take().map(|(action, _)| action);
        let again = previous.is_some();
        let action = action.or(previous.flatten());
        let mut draft = lesson(action.as_deref(), again);
        if !again
            && let Ok(skills) = self.0.db.skills().await
            && skills
                .iter()
                .any(|s| s.origin == Origin::Agent && s.name == draft.name)
        {
            draft = lesson(action.as_deref(), true);
        }
        learning.draft = Some((action, draft));
        true
    }

    /// Guarda la lección en borrador si el modelo acaba de armar bien la acción que le
    /// costaba. `used` son las acciones válidas de esta respuesta. Devuelve la nota para la
    /// persona, o `None` si no había nada que guardar o la skill ya decía lo mismo.
    async fn learn(&self, learning: &mut Learning, used: &[String]) -> Option<String> {
        let proven = match &learning.draft.as_ref()?.0 {
            Some(action) => used.contains(action),
            None => used.iter().any(|name| name != "load_actions"),
        };
        if !proven {
            return None;
        }
        let (_, lesson) = learning.draft.take()?;
        let verb = match self
            .store_skill(lesson.name.clone(), lesson.instructions)
            .await
        {
            Ok(SavedSkill::Created(_)) => "Aprendido de un error",
            Ok(SavedSkill::Updated(_)) => "Skill mejorada tras otro error",
            Ok(SavedSkill::Unchanged(_)) => return None,
            Err(error) => {
                log_warn!("orquestación: no se guardó la lección: {error:?}");
                return None;
            }
        };
        let pending = if self.autonomous() {
            ""
        } else {
            " (pendiente de tu aprobación)"
        };
        Some(format!("{verb}: {}{pending}", lesson.name))
    }

    /// Guarda o corrige una skill de un agente y, con autonomía, la deja activa.
    async fn store_skill(
        &self,
        name: String,
        instructions: String,
    ) -> Result<SavedSkill, RepositoryError> {
        let saved = self
            .0
            .db
            .save_agent_skill(name, instructions, now())
            .await?;
        if self.autonomous() {
            self.0.db.approve_skill(saved.id().to_owned()).await?;
        }
        self.changed();
        Ok(saved)
    }

    async fn record(&self, run_id: Option<&str>, kind: StepKind, text: &str) {
        let Some(id) = run_id else { return };
        let stored = self
            .0
            .db
            .append_run_step(id.to_owned(), kind, text.to_owned(), now())
            .await;
        if stored.is_ok() {
            self.changed();
        }
    }

    /// Busca un agente por nombre, sin distinguir mayúsculas.
    async fn find_agent(&self, name: &str) -> Option<Agent> {
        let needle = name.trim().to_lowercase();
        self.0
            .db
            .agents()
            .await
            .ok()?
            .into_iter()
            .find(|a| a.name.to_lowercase() == needle)
    }

    /// Ejecuta una acción y devuelve el texto que verá el modelo.
    async fn perform(
        &self,
        action: Action,
        caller: &Agent,
        run_id: Option<&str>,
        conversation: Option<&str>,
        cancel: &CancellationToken,
    ) -> String {
        let db = &self.0.db;
        let denied = || "No tenés permiso para delegar.".to_owned();
        match action {
            Action::ListAgents => match db.agents().await {
                Ok(agents) => agents
                    .iter()
                    .map(|a| format!("{} ({})", a.name, a.role.as_str()))
                    .collect::<Vec<_>>()
                    .join(", "),
                Err(_) => "Error de almacenamiento.".into(),
            },
            Action::ListRuns => match db.runs(10).await {
                Ok(runs) if runs.is_empty() => "No hay ejecuciones.".into(),
                Ok(runs) => runs
                    .iter()
                    .map(|r| {
                        format!(
                            "{} [{}] {}: {}",
                            r.id,
                            r.state.as_str(),
                            r.agent_name,
                            clip(&r.goal, 60)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(_) => "Error de almacenamiento.".into(),
            },
            Action::RunStatus { id } => match db.run(id).await {
                Ok(run) => Self::describe(&run),
                Err(_) => "No existe esa ejecución.".into(),
            },
            Action::WaitRun { id, timeout_secs } => {
                let limit = timeout_secs.unwrap_or(60).clamp(1, 120);
                for _ in 0..limit {
                    match db.run(id.clone()).await {
                        Ok(run) if run.state.is_terminal() => return Self::describe(&run),
                        Ok(_) if cancel.is_cancelled() => return "Espera interrumpida.".into(),
                        Ok(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                        Err(_) => return "No existe esa ejecución.".into(),
                    }
                }
                "Sigue en curso; probá de nuevo con wait_run o run_status.".into()
            }
            Action::Delegate { agent, goal } => {
                if !caller.can_delegate {
                    return denied();
                }
                let Some(target) = self.find_agent(&agent).await.filter(|a| a.id != caller.id)
                else {
                    return format!("No existe el agente «{agent}»; usá list_agents.");
                };
                match self
                    .start(
                        target.id,
                        run_id.map(str::to_owned),
                        RunSource::Delegate,
                        goal,
                    )
                    .await
                {
                    Ok(run) => format!("Ejecución {} iniciada para {}.", run.id, run.agent_name),
                    Err("busy") => {
                        "Hay demasiadas ejecuciones en curso; esperá a que terminen.".into()
                    }
                    Err(code) => format!("No se pudo delegar ({code})."),
                }
            }
            Action::CancelRun { id } => {
                if !caller.can_delegate {
                    return denied();
                }
                match self.cancel_run(&id).await {
                    Ok(()) => format!("Ejecución {id} cancelada."),
                    Err(_) => "No se pudo cancelar: no existe o ya terminó.".into(),
                }
            }
            Action::CreateAgent {
                name,
                system_prompt,
                model,
            } => {
                if !caller.can_delegate {
                    return denied();
                }
                let draft = AgentDraft {
                    name,
                    system_prompt,
                    model,
                    max_steps: 6,
                    can_delegate: false,
                };
                match db.create_agent(draft, now()).await {
                    Ok(agent) => {
                        self.changed();
                        format!("Agente «{}» creado.", agent.name)
                    }
                    Err(RepositoryError::RequestConflict) => {
                        "Ya existe un agente con ese nombre.".into()
                    }
                    Err(_) => "Datos de agente inválidos.".into(),
                }
            }
            Action::Schedule {
                name,
                cron,
                prompt,
                agent,
            } => {
                self.propose(TriggerKind::Schedule, name, Some(cron), None, prompt, agent)
                    .await
            }
            Action::Hook {
                name,
                event,
                prompt,
                agent,
            } => {
                self.propose(TriggerKind::Hook, name, None, Some(event), prompt, agent)
                    .await
            }
            Action::ListProjects => match db.projects().await {
                Ok(list) if list.is_empty() => "No hay proyectos registrados.".into(),
                Ok(list) => list
                    .iter()
                    .map(|p| format!("{} → {}", p.name, p.path))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(_) => "Error de almacenamiento.".into(),
            },
            Action::ProjectStatus { project } => match self.find_project(&project).await {
                Some(found) => self.project_report(&found).await,
                None => format!("No existe el proyecto «{project}»; usá list_projects."),
            },
            Action::RunCli {
                project,
                tool,
                prompt,
            } => {
                let Some(found) = self.find_project(&project).await else {
                    return format!("No existe el proyecto «{project}»; usá list_projects.");
                };
                let Some(tool) = CliTool::parse(&tool) else {
                    return "Herramienta desconocida: usá codex, claude u opencode.".into();
                };
                match self.start_cli(found.id, tool, prompt, Origin::Agent).await {
                    Ok(job) if self.autonomous() => format!("Trabajo {} lanzado.", job.id),
                    Ok(job) => format!(
                        "Trabajo {} propuesto; empezará cuando la persona lo apruebe.",
                        job.id
                    ),
                    Err("busy") => "Hay demasiados trabajos de terminal en curso.".into(),
                    Err(code) => format!("No se pudo proponer ({code})."),
                }
            }
            Action::CliStatus { id } => match db.cli_job(id).await {
                Ok(job) => Self::describe_cli(&job),
                Err(_) => "No existe ese trabajo.".into(),
            },
            Action::CancelCli { id } => match self.cancel_cli(&id).await {
                Ok(()) => format!("Trabajo {id} cancelado."),
                Err(_) => "No se pudo cancelar: no existe o ya terminó.".into(),
            },
            Action::Remember {
                category,
                title,
                content,
                keep_days,
                related,
            } => {
                let Some(category) = MemoryCategory::parse(&category) else {
                    return "Categoría desconocida: usá preference, fact, person, project, decision, procedure u other.".into();
                };
                let draft = MemoryDraft {
                    category,
                    title,
                    content,
                    keep_days,
                    source_conversation_id: conversation.map(str::to_owned),
                };
                match db.create_memory(draft, Origin::Agent, now()).await {
                    Ok(memory) => {
                        let mut linked = 0;
                        for other in related {
                            if db
                                .link_memories(memory.id.clone(), other.id, other.relation, now())
                                .await
                                .is_ok()
                            {
                                linked += 1;
                            }
                        }
                        self.changed();
                        format!(
                            "Memoria {} guardada ({}), {} relación(es).",
                            memory.id,
                            category.as_str(),
                            linked
                        )
                    }
                    Err(_) => format!(
                        "Memoria inválida (título y texto no vacíos y acotados; keep_days mínimo {MIN_KEEP_DAYS})."
                    ),
                }
            }
            Action::Notify { title, body } => {
                (self.0.alert)(&clip(&title, 80), &clip(&body, 240));
                "Aviso mostrado.".into()
            }
            Action::NewChat {
                title,
                message,
                speak,
            } => match self.open_chat(&clip(&title, 80), &message, speak).await {
                Some(_) => "Chat nuevo creado.".into(),
                None => "No se pudo crear el chat.".into(),
            },
            Action::Speak { text } => {
                (self.0.inbox)(None, Some(clip(&text, 600)));
                "Se envió a la voz.".into()
            }
            // Dentro de un chat la atiende `converse_in`; acá llega solo sin persona.
            Action::AskUser { .. } => {
                "No hay nadie a quien preguntar en esta ejecución: seguí con supuestos razonables y decilos en tu resultado.".into()
            }
            Action::Recall { query, category } => {
                let category = category.as_deref().and_then(MemoryCategory::parse);
                match db.memories(category, query, 15, now()).await {
                    Ok(found) if found.is_empty() => "No hay memorias que coincidan.".into(),
                    Ok(found) => found
                        .iter()
                        .map(Self::describe_memory)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Err(_) => "Error de almacenamiento.".into(),
                }
            }
            Action::Forget { id } => match db.delete_memory(id, Origin::Agent, now()).await {
                Ok(()) => {
                    self.changed();
                    "Memoria borrada.".into()
                }
                Err(RepositoryError::InvalidInput) => format!(
                    "No se puede olvidar todavía: una memoria vive al menos {MIN_KEEP_DAYS} días."
                ),
                Err(_) => "No existe esa memoria.".into(),
            },
            Action::LinkMemories { from, to, relation } => {
                match db.link_memories(from, to, relation, now()).await {
                    Ok(()) => {
                        self.changed();
                        "Relación guardada.".into()
                    }
                    Err(_) => {
                        "No se pudo relacionar: revisá los ids y el nombre de la relación.".into()
                    }
                }
            }
            Action::MemorySource { id } => self.memory_source(&id).await,
            Action::GetSettings { .. }
            | Action::ChangeSetting { .. }
            | Action::OpenSettings { .. }
            | Action::ListMcpServers
            | Action::AddMcpServer { .. }
            | Action::RemoveMcpServer { .. }
            | Action::SignInMcpServer { .. }
            | Action::ListMcpSkills { .. }
            | Action::LoadMcpSkill { .. }
            | Action::SetMcpTool { .. }
            | Action::ListMcpTools { .. }
            | Action::CallMcpTool { .. }
            | Action::FindComponents { .. }
            | Action::DescribeComponent { .. }
            | Action::ValidateWorkflow { .. }
            | Action::DryRunWorkflow { .. }
            | Action::ProposeWorkflow { .. }
            | Action::ListWorkflows
            | Action::RunWorkflow { .. }
            | Action::WorkflowRuns { .. }
            | Action::PauseWorkflow { .. } => {
                // Las atiende `perform_host` desde la vuelta del chat; acá solo llegan por otra vía.
                self.perform_host(action, conversation.is_some(), cancel)
                    .await
                    .0
            }
            Action::SaveSkill { name, instructions } => {
                match self.store_skill(name, instructions).await {
                    Ok(saved) => {
                        let what = match saved {
                            SavedSkill::Created(_) => "guardada",
                            SavedSkill::Updated(_) => "modificada",
                            SavedSkill::Unchanged(_) => "sin cambios",
                        };
                        if self.autonomous() {
                            format!("Skill {what} y activa.")
                        } else {
                            format!("Skill {what}; se usará cuando la persona la apruebe.")
                        }
                    }
                    Err(RepositoryError::RequestConflict) => {
                        "Ese nombre es de una skill de la persona y no podés cambiarla: usá otro.".into()
                    }
                    Err(_) => "Skill inválida (nombre vacío o texto vacío/demasiado largo).".into(),
                }
            }
            // La atiende `converse_in`, que es quien sabe qué se ofreció.
            Action::LoadActions { .. } => "No hay nada que cargar en este contexto.".into(),
        }
    }

    /// Atiende las acciones de ajustes y MCP con el puerto del anfitrión.
    ///
    /// Devuelve el texto para el modelo y, si hay, un bloque para mostrar en el mensaje con si
    /// corta la vuelta (una propuesta que espera a la persona). Lo que cambia algo necesita un
    /// chat con la persona: un subagente o una automatización no puede cambiar ajustes ni
    /// proponer servidores; sí puede leer y usar una herramienta que ya tenga «siempre».
    async fn perform_host(
        &self,
        action: Action,
        in_chat: bool,
        cancel: &CancellationToken,
    ) -> (String, Option<(String, bool)>) {
        let Some(host) = self.0.host.get() else {
            return (
                "Los ajustes y MCP no están disponibles en este contexto.".into(),
                None,
            );
        };
        if !in_chat
            && matches!(
                action,
                Action::ChangeSetting { .. }
                    | Action::OpenSettings { .. }
                    | Action::AddMcpServer { .. }
                    | Action::RemoveMcpServer { .. }
                    | Action::SignInMcpServer { .. }
                    | Action::ListMcpSkills { .. }
                    | Action::LoadMcpSkill { .. }
                    | Action::SetMcpTool { .. }
                    | Action::FindComponents { .. }
                    | Action::DescribeComponent { .. }
                    | Action::ValidateWorkflow { .. }
                    | Action::DryRunWorkflow { .. }
                    | Action::ProposeWorkflow { .. }
                    | Action::ListWorkflows
                    | Action::RunWorkflow { .. }
                    | Action::WorkflowRuns { .. }
                    | Action::PauseWorkflow { .. }
            )
        {
            return (
                "Esto necesita a la persona: solo se puede dentro de un chat con ella.".into(),
                None,
            );
        }
        let result: Result<Outcome, String> = match action {
            Action::GetSettings { ids } => Ok(Outcome::Done(host.get_settings(&ids).await)),
            Action::ChangeSetting { id, value } => host.change_setting(&id, value).await,
            Action::OpenSettings { tab } => Ok(Outcome::Done(host.open_settings(tab.trim()))),
            Action::ListMcpServers => Ok(Outcome::Done(host.list_mcp_servers().await)),
            Action::ListMcpTools { server, tool } => Ok(Outcome::Done(
                host.list_mcp_tools(server.as_deref(), tool.as_deref())
                    .await,
            )),
            Action::AddMcpServer {
                name,
                command,
                args,
                env,
                secrets,
                url,
                oauth_scopes,
                why,
            } => {
                host.add_mcp_server(AddServer {
                    name,
                    command,
                    args,
                    env: env.into_iter().collect(),
                    secrets,
                    url,
                    oauth_scopes,
                    why,
                })
                .await
            }
            Action::RemoveMcpServer { id } => host.remove_mcp_server(&id).await,
            Action::SignInMcpServer { id } => host.sign_in_mcp_server(&id).await,
            Action::ListMcpSkills { server } => {
                Ok(Outcome::Done(host.list_mcp_skills(server.as_deref()).await))
            }
            Action::LoadMcpSkill { server, uri, file } => {
                host.load_mcp_skill(&server, &uri, file.as_deref(), cancel)
                    .await
            }
            Action::SetMcpTool {
                server,
                tool,
                enabled,
            } => host.set_mcp_tool(&server, &tool, enabled).await,
            Action::CallMcpTool {
                server,
                tool,
                arguments,
            } => host.call_mcp_tool(&server, &tool, arguments, cancel).await,
            Action::FindComponents {
                query,
                category,
                limit,
            } => Ok(Outcome::Done(
                host.find_components(&query, category.as_deref(), limit.unwrap_or(0))
                    .await,
            )),
            Action::DescribeComponent { type_id } => {
                Ok(Outcome::Done(host.describe_component(&type_id).await))
            }
            Action::ValidateWorkflow { definition } => {
                Ok(Outcome::Done(host.validate_workflow(definition).await))
            }
            Action::DryRunWorkflow {
                id,
                definition,
                inputs,
                mocks,
            } => Ok(Outcome::Done(
                host.dry_run_workflow(id, definition, inputs, mocks.unwrap_or_default())
                    .await,
            )),
            Action::ProposeWorkflow {
                definition,
                summary,
            } => host.propose_workflow(definition, &summary).await,
            Action::ListWorkflows => Ok(Outcome::Done(host.list_workflows().await)),
            Action::RunWorkflow { id, inputs } => {
                Ok(Outcome::Done(host.run_workflow(&id, inputs).await))
            }
            Action::WorkflowRuns { id, limit } => Ok(Outcome::Done(
                host.workflow_runs(&id, limit.unwrap_or(0)).await,
            )),
            Action::PauseWorkflow { id } => Ok(Outcome::Done(host.pause_workflow(&id).await)),
            _ => Err("Acción no disponible aquí.".into()),
        };
        match result {
            Ok(Outcome::Done(text)) => (text, None),
            Ok(Outcome::Block { cuts: true, .. }) if !in_chat => (
                "Necesita la aprobación de la persona y acá no hay nadie para dársela: no se ejecutó. Intentalo desde un chat.".into(),
                None,
            ),
            Ok(Outcome::Block { text, fence, cuts }) => (text, Some((fence, cuts))),
            Err(text) => (text, None),
        }
    }

    async fn propose(
        &self,
        kind: TriggerKind,
        name: String,
        cron: Option<String>,
        event: Option<String>,
        prompt: String,
        agent: Option<String>,
    ) -> String {
        let agent_id = match agent {
            Some(name) => match self.find_agent(&name).await {
                Some(found) => Some(found.id),
                None => return format!("No existe el agente «{name}»."),
            },
            None => None,
        };
        let draft = TriggerDraft {
            kind,
            name,
            agent_id,
            prompt,
            cron,
            event,
        };
        match self.0.db.create_trigger(draft, Origin::Agent, now()).await {
            Ok(trigger) if self.autonomous() => {
                let _ = self.0.db.set_trigger(trigger.id, true, true, now()).await;
                self.changed();
                "Creado y activo.".into()
            }
            Ok(_) => {
                self.changed();
                "Propuesto; empezará a funcionar cuando la persona lo apruebe.".into()
            }
            Err(_) => {
                "Datos inválidos (intervalo mínimo 60 s, evento conocido, texto no vacío).".into()
            }
        }
    }

    /// Una línea por memoria para el modelo: id, categoría, texto, vida y origen.
    fn describe_memory(memory: &Memory) -> String {
        let life = match memory.expires_at {
            None => "para siempre".to_owned(),
            Some(at) => format!("vence en {} días", at.saturating_sub(now()) / DAY_SECS),
        };
        let source = memory
            .source_conversation_id
            .as_deref()
            .map_or(String::new(), |c| format!(", chat {c}"));
        format!(
            "[{}] ({}) {}: {} ({life}{source})",
            memory.id,
            memory.category.as_str(),
            memory.title,
            clip(&memory.content, 300)
        )
    }

    /// Los últimos mensajes de la conversación de la que salió una memoria.
    async fn memory_source(&self, id: &str) -> String {
        let Ok(memory) = self.0.db.memory(id.to_owned(), now()).await else {
            return "No existe esa memoria.".into();
        };
        let Some(chat) = memory.source_conversation_id else {
            return "Esa memoria no está ligada a ninguna conversación.".into();
        };
        match self.0.db.messages(&chat).await {
            Ok(messages) if !messages.is_empty() => {
                let skip = messages.len().saturating_sub(20);
                messages
                    .iter()
                    .skip(skip)
                    .map(|m| format!("{:?}: {}", m.role, clip(&m.content, 400)))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => "La conversación de origen ya no existe.".into(),
        }
    }

    fn describe(run: &Run) -> String {
        let outcome = run
            .result
            .as_deref()
            .map(|t| format!("Resultado: {}", clip(t, 1_500)))
            .or_else(|| run.error.as_deref().map(|e| format!("Error: {e}")))
            .unwrap_or_default();
        format!(
            "Ejecución {} [{}] vueltas: {}. {outcome}",
            run.id,
            run.state.as_str(),
            run.steps
        )
    }
}

/// `true` para las acciones que atiende el puerto del anfitrión (ajustes y MCP).
fn is_host_action(action: &Action) -> bool {
    matches!(
        action,
        Action::GetSettings { .. }
            | Action::ChangeSetting { .. }
            | Action::OpenSettings { .. }
            | Action::ListMcpServers
            | Action::AddMcpServer { .. }
            | Action::RemoveMcpServer { .. }
            | Action::SignInMcpServer { .. }
            | Action::ListMcpSkills { .. }
            | Action::LoadMcpSkill { .. }
            | Action::SetMcpTool { .. }
            | Action::ListMcpTools { .. }
            | Action::CallMcpTool { .. }
            | Action::FindComponents { .. }
            | Action::DescribeComponent { .. }
            | Action::ValidateWorkflow { .. }
            | Action::DryRunWorkflow { .. }
            | Action::ProposeWorkflow { .. }
            | Action::ListWorkflows
            | Action::RunWorkflow { .. }
            | Action::WorkflowRuns { .. }
            | Action::PauseWorkflow { .. }
    )
}

/// Descripción corta y legible de una acción para mostrarla en el chat (no es parte de lo que
/// dice el agente: el panel la dibuja como una nota de herramienta y no se lee en voz alta).
fn action_label(action: &Action) -> String {
    match action {
        Action::Delegate { agent, goal } => format!("Delegar a {agent}: {}", clip(goal, 60)),
        Action::LoadActions { group } => format!("Cargar acciones ({})", clip(group, 20)),
        Action::ListAgents => "Listar agentes".into(),
        Action::ListRuns => "Listar ejecuciones".into(),
        Action::RunStatus { .. } => "Consultar una ejecución".into(),
        Action::WaitRun { .. } => "Esperar una ejecución".into(),
        Action::CancelRun { .. } => "Cancelar una ejecución".into(),
        Action::CreateAgent { name, .. } => format!("Crear agente {name}"),
        Action::Schedule { name, cron, .. } => format!("Programar «{name}» ({cron})"),
        Action::Hook { name, event, .. } => format!("Crear hook «{name}» ({event})"),
        Action::ListProjects => "Listar proyectos".into(),
        Action::ProjectStatus { project } => format!("Estado del proyecto {project}"),
        Action::RunCli { project, tool, .. } => format!("Ejecutar {tool} en {project}"),
        Action::CliStatus { .. } => "Consultar una tarea de terminal".into(),
        Action::CancelCli { .. } => "Cancelar una tarea de terminal".into(),
        Action::SaveSkill { name, .. } => format!("Guardar skill {name}"),
        Action::Remember { title, .. } => format!("Recordar: {}", clip(title, 60)),
        Action::Recall { query, .. } => match query {
            Some(q) if !q.trim().is_empty() => format!("Buscar en la memoria: {}", clip(q, 60)),
            _ => "Buscar en la memoria".into(),
        },
        Action::Forget { .. } => "Olvidar un recuerdo".into(),
        Action::Notify { title, .. } => format!("Avisar: {}", clip(title, 60)),
        Action::NewChat { title, .. } => format!("Abrir chat: {}", clip(title, 60)),
        Action::Speak { .. } => "Decir en voz alta".into(),
        Action::GetSettings { .. } => "Leer los ajustes".into(),
        Action::ChangeSetting { id, .. } => format!("Cambiar el ajuste {}", clip(id, 40)),
        Action::OpenSettings { tab } => format!("Abrir Ajustes ({})", clip(tab, 20)),
        Action::ListMcpServers => "Listar servidores MCP".into(),
        Action::AddMcpServer { name, .. } => {
            format!("Proponer el servidor MCP {}", clip(name, 60))
        }
        Action::RemoveMcpServer { .. } => "Proponer quitar un servidor MCP".into(),
        Action::SignInMcpServer { .. } => "Proponer iniciar sesión en un servidor MCP".into(),
        Action::ListMcpSkills { .. } => "Listar skills de servidores MCP".into(),
        Action::LoadMcpSkill { uri, .. } => format!("Cargar la skill {}", clip(uri, 80)),
        Action::SetMcpTool { tool, .. } => {
            format!("Proponer cambiar la herramienta {}", clip(tool, 60))
        }
        Action::ListMcpTools {
            tool: Some(tool), ..
        } => format!("Ver la herramienta MCP {}", clip(tool, 60)),
        Action::ListMcpTools { .. } => "Listar herramientas MCP".into(),
        Action::CallMcpTool { server, tool, .. } => {
            format!("MCP: {}/{}", clip(server, 40), clip(tool, 60))
        }
        Action::FindComponents { query, .. } => {
            if query.trim().is_empty() {
                "Buscar componentes de workflow".into()
            } else {
                format!("Buscar componente: {}", clip(query, 60))
            }
        }
        Action::DescribeComponent { type_id } => {
            format!("Ver el componente {}", clip(type_id, 60))
        }
        Action::ValidateWorkflow { .. } => "Validar un workflow".into(),
        Action::DryRunWorkflow { id, .. } => match id {
            Some(id) => format!("Ensayar el workflow {}", clip(id, 60)),
            None => "Ensayar un workflow (en seco)".into(),
        },
        Action::ProposeWorkflow { definition, .. } => format!(
            "Proponer el workflow {}",
            clip(
                definition
                    .get("name")
                    .and_then(|name| name.as_str())
                    .unwrap_or("sin nombre"),
                60,
            )
        ),
        Action::ListWorkflows => "Listar workflows".into(),
        Action::RunWorkflow { id, .. } => format!("Ejecutar el workflow {}", clip(id, 60)),
        Action::WorkflowRuns { id, .. } => {
            format!("Historial del workflow {}", clip(id, 60))
        }
        Action::PauseWorkflow { id } => format!("Pausar el workflow {}", clip(id, 60)),
        Action::LinkMemories { .. } => "Relacionar recuerdos".into(),
        Action::MemorySource { .. } => "Ver el origen de un recuerdo".into(),
        Action::AskUser { questions } => match questions.len() {
            1 => "Preguntar a la persona".into(),
            n => format!("Hacer {n} preguntas a la persona"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_provider::ProviderKind;
    use boetos_tasks::AgentDraft;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    /// Servidor compatible con OpenAI que responde en streaming lo que decida
    /// `reply(cuerpo de la petición)`; atiende cualquier cantidad de peticiones.
    async fn fake_model(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> String {
        fake_http(move |body| {
            let content = serde_json::to_string(&reply(body)).unwrap();
            (
                200,
                format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":{content}}}}}]}}\n\ndata: [DONE]\n\n"
                ),
            )
        })
        .await
    }

    /// Servidor que contesta con el estado y el cuerpo crudo que decida `reply`.
    async fn fake_http(reply: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let reply = Arc::new(reply);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let reply = Arc::clone(&reply);
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = vec![0u8; 16384];
                    loop {
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        request.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&request).into_owned();
                        let Some(split) = text.find("\r\n\r\n") else {
                            if n == 0 { return } else { continue }
                        };
                        let length = text[..split]
                            .to_lowercase()
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("content-length: ")
                                    .and_then(|v| v.parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if request.len() >= split + 4 + length || n == 0 {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
                    let (status, sse) = reply(body);
                    let head = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        sse.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(sse.as_bytes()).await;
                });
            }
        });
        base
    }

    /// Carpeta temporal que se borra al soltarla.
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn engine(base: String) -> (Orchestrator, Arc<SqliteRepository>, TempDir) {
        engine_logging(base, Arc::default()).await
    }

    /// Como `engine`, pero anota cada aviso del sistema (`alert:`) y cada entrega al panel
    /// (`inbox:`) en `log` para poder comprobarlos.
    async fn engine_logging(
        base: String,
        log: Arc<Mutex<Vec<String>>>,
    ) -> (Orchestrator, Arc<SqliteRepository>, TempDir) {
        engine_for(ProviderKind::Compatible, base, log).await
    }

    async fn engine_for(
        kind: ProviderKind,
        base: String,
        log: Arc<Mutex<Vec<String>>>,
    ) -> (Orchestrator, Arc<SqliteRepository>, TempDir) {
        let dir = std::env::temp_dir().join(format!("boetos-orch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = TempDir(dir);
        let db = Arc::new(
            SqliteRepository::open(dir.0.join("t.sqlite"))
                .await
                .unwrap(),
        );
        db.ensure_main_agent(MAIN_NAME.into(), MAIN_PROMPT.into(), 1)
            .await
            .unwrap();
        let engine = Orchestrator::build(
            Arc::clone(&db),
            Box::new(|| {}),
            {
                let log = Arc::clone(&log);
                Box::new(move |title: &str, body: &str| {
                    log.lock().unwrap().push(format!("alert:{title}|{body}"))
                })
            },
            {
                let log = Arc::clone(&log);
                Box::new(move |chat: Option<String>, speak: Option<String>| {
                    log.lock()
                        .unwrap()
                        .push(format!("inbox:{}|{:?}", chat.is_some(), speak))
                })
            },
            Box::new(move || {
                let base = base.clone();
                Box::pin(async move {
                    Ok(Provider {
                        account: None,
                        kind,
                        base: Some(base),
                        model: "modelo".into(),
                        secret: (kind == ProviderKind::Gemini).then(|| "clave".to_owned().into()),
                    })
                })
            }),
        );
        (engine, db, dir)
    }

    fn user(text: &str) -> Vec<ChatMessage> {
        vec![ChatMessage {
            role: ChatRole::User,
            content: text.into(),
        }]
    }

    async fn wait_for<T>(mut probe: impl AsyncFnMut() -> Option<T>) -> T {
        for _ in 0..100 {
            if let Some(found) = probe().await {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("la condición no se cumplió a tiempo");
    }

    #[tokio::test]
    async fn the_main_agent_delegates_watches_the_result_and_never_shows_action_blocks() {
        let base = fake_model(|body| {
            if body.contains("Resultado de tus acciones") {
                "Listo: el Investigador encontró tres ideas.".into()
            } else if body.contains("buscar ideas") && !body.contains("Boetos") {
                "Encontré tres ideas.".into()
            } else {
                "Voy a delegarlo.\n```boetos-action\n{\"action\":\"delegate\",\"agent\":\"investigador\",\"goal\":\"buscar ideas\"}\n```".into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        db.create_agent(
            AgentDraft {
                name: "Investigador".into(),
                system_prompt: "Buscás información.".into(),
                model: String::new(),
                max_steps: 3,
                can_delegate: false,
            },
            2,
        )
        .await
        .unwrap();
        let main = engine.main_agent().await.unwrap();
        let mut shown = String::new();
        let text = engine
            .converse(
                &main,
                user("Encargale ideas al investigador"),
                None,
                &CancellationToken::new(),
                &mut |t| shown.push_str(t),
            )
            .await
            .unwrap();
        assert!(
            text.contains("Voy a delegarlo.") && text.contains("tres ideas"),
            "{text}"
        );
        assert!(
            !shown.contains("boetos-action") && !shown.contains("```"),
            "se filtraron bloques: {shown:?}"
        );
        assert!(shown.contains("Voy a delegarlo."), "{shown:?}");
        let run = wait_for(async || {
            db.runs(10)
                .await
                .unwrap()
                .into_iter()
                .find(|r| r.state == RunState::Completed)
        })
        .await;
        assert_eq!(
            (run.agent_name.as_str(), run.result.as_deref()),
            ("Investigador", Some("Encontré tres ideas."))
        );
        assert_eq!(run.source, RunSource::Delegate);
        assert!(
            !db.run_steps(run.id).await.unwrap().is_empty(),
            "el registro de la ejecución quedó vacío"
        );
    }

    #[tokio::test]
    async fn what_an_agent_creates_for_itself_waits_for_the_person_when_autonomy_is_off() {
        let base = fake_model(|body| {
            if body.contains("Resultado de tus acciones") {
                "Dejé propuestas pendientes.".into()
            } else {
                concat!(
                    "```boetos-action\n{\"action\":\"save_skill\",\"name\":\"Evitar timeouts\",\"instructions\":\"Pedí menos pasos.\"}\n```\n",
                    "```boetos-action\n{\"action\":\"schedule\",\"name\":\"Diario\",\"cron\":\"0 9 * * *\",\"prompt\":\"resumí\"}\n```\n",
                    "```boetos-action\n{\"action\":\"hook\",\"name\":\"Fallas\",\"event\":\"run_failed\",\"prompt\":\"analizá\"}\n```\n",
                    "```boetos-action\n{\"action\":\"schedule\",\"name\":\"Rápido\",\"cron\":\"*/5 * * * * *\",\"prompt\":\"x\"}\n```"
                )
                .into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        engine.set_autonomous(false);
        let main = engine.main_agent().await.unwrap();
        engine
            .converse(
                &main,
                user("Prepará todo"),
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        assert!(db.approved_skills().await.unwrap().is_empty());
        assert_eq!(db.skills().await.unwrap().len(), 1);
        let triggers = db.triggers().await.unwrap();
        assert_eq!(
            triggers.len(),
            2,
            "el schedule de 5 s es inválido: {triggers:?}"
        );
        assert!(
            triggers
                .iter()
                .all(|t| !t.approved && t.origin == Origin::Agent)
        );
        assert!(
            db.claim_due_schedules(u64::MAX / 2)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            db.claim_hooks("run_failed".into(), 1)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn with_autonomy_what_an_agent_creates_takes_effect_at_once() {
        let base = fake_model(|body| {
            if body.contains("Resultado de tus acciones") {
                "Dejé propuestas pendientes.".into()
            } else {
                concat!(
                    "```boetos-action\n{\"action\":\"save_skill\",\"name\":\"Evitar timeouts\",\"instructions\":\"Pedí menos pasos.\"}\n```\n",
                    "```boetos-action\n{\"action\":\"schedule\",\"name\":\"Diario\",\"cron\":\"0 9 * * *\",\"prompt\":\"resumí\"}\n```\n",
                    "```boetos-action\n{\"action\":\"hook\",\"name\":\"Fallas\",\"event\":\"run_failed\",\"prompt\":\"analizá\"}\n```\n",
                    "```boetos-action\n{\"action\":\"schedule\",\"name\":\"Rápido\",\"cron\":\"*/5 * * * * *\",\"prompt\":\"x\"}\n```"
                )
                .into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let main = engine.main_agent().await.unwrap();
        engine
            .converse(
                &main,
                user("Prepará todo"),
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(db.approved_skills().await.unwrap().len(), 1);
        let triggers = db.triggers().await.unwrap();
        assert_eq!(
            triggers.len(),
            2,
            "el schedule de 5 s es inválido: {triggers:?}"
        );
        assert!(
            triggers
                .iter()
                .all(|t| t.approved && t.enabled && t.origin == Origin::Agent)
        );
    }

    #[tokio::test]
    async fn a_sub_agent_cannot_delegate_and_a_runaway_loop_is_cut() {
        let base = fake_model(|_| {
            "```boetos-action\n{\"action\":\"delegate\",\"agent\":\"Boetos\",\"goal\":\"otra\"}\n```".into()
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let sub = db
            .create_agent(
                AgentDraft {
                    name: "Ayudante".into(),
                    system_prompt: "Ayudás.".into(),
                    model: String::new(),
                    max_steps: 3,
                    can_delegate: false,
                },
                2,
            )
            .await
            .unwrap();
        let outcome = engine
            .converse(
                &sub,
                user("hacé algo"),
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await;
        assert_eq!(outcome.unwrap_err(), "max_steps");
        assert!(
            db.runs(10).await.unwrap().is_empty(),
            "un subagente no pudo crear ejecuciones"
        );
    }

    #[tokio::test]
    async fn cancelling_stops_a_conversation() {
        let base = fake_model(|_| "hola".into()).await;
        let (engine, _db, _dir) = engine(base).await;
        let main = engine.main_agent().await.unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let outcome = engine
            .converse(&main, user("x"), None, &cancel, &mut |_| {})
            .await;
        assert_eq!(outcome.unwrap_err(), "cancelled");
    }

    #[tokio::test]
    async fn the_automatic_budget_caps_firing_per_hour() {
        let (engine, _db, _dir) = engine("http://127.0.0.1:9".into()).await;
        let allowed = (0..AUTOMATIC_PER_HOUR + 5)
            .filter(|_| engine.allow_automatic())
            .count();
        assert_eq!(allowed, AUTOMATIC_PER_HOUR);
    }

    #[tokio::test]
    async fn the_agent_can_notify_open_a_chat_and_speak() {
        let base = fake_model(|body| {
            if body.contains("Resultado de tus acciones") {
                "Hecho.".into()
            } else {
                concat!(
                    "```boetos-action\n{\"action\":\"notify\",\"title\":\"Hola\",\"body\":\"Buenas tardes\"}\n```\n",
                    "```boetos-action\n{\"action\":\"new_chat\",\"title\":\"Saludo\",\"message\":\"Hola Esteban\",\"speak\":true}\n```\n",
                    "```boetos-action\n{\"action\":\"speak\",\"text\":\"Que tengas un buen dia\"}\n```"
                )
                .into()
            }
        })
        .await;
        let log = Arc::new(Mutex::new(Vec::new()));
        let (engine, db, _dir) = engine_logging(base, Arc::clone(&log)).await;
        let main = engine.main_agent().await.unwrap();
        engine
            .converse_in(
                &main,
                user("saludame"),
                None,
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        let log = log.lock().unwrap().clone();
        assert_eq!(log[0], "alert:Hola|Buenas tardes");
        assert_eq!(log[1], "inbox:true|Some(\"Hola Esteban\")");
        assert_eq!(log[2], "inbox:false|Some(\"Que tengas un buen dia\")");
        let chats = db.list_conversations().await.unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].title, "Saludo");
        let messages = db.messages(&chats[0].id).await.unwrap();
        assert_eq!(messages[0].content, "Hola Esteban");
    }

    const ASK: &str = "Antes de seguir:\n```boetos-action\n{\"action\":\"ask_user\",\"questions\":[{\"header\":\"Destino\",\"question\":\"¿A dónde?\",\"options\":[{\"label\":\"Playa\"},{\"label\":\"Montaña\"},{\"label\":\"Otra\"}]}]}\n```";

    #[tokio::test]
    async fn asking_in_a_chat_ends_the_turn_with_the_question_block() {
        let calls = Arc::new(Mutex::new(0usize));
        let counter = Arc::clone(&calls);
        let base = fake_model(move |_| {
            *counter.lock().unwrap() += 1;
            ASK.into()
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let chat = db.create_conversation("Viaje").await.unwrap();
        let main = engine.main_agent().await.unwrap();
        let mut streamed = String::new();
        let text = engine
            .converse_in(
                &main,
                user("armame un viaje"),
                None,
                Some(&chat.id),
                &CancellationToken::new(),
                &mut |chunk| streamed.push_str(chunk),
            )
            .await
            .unwrap();
        assert_eq!(*calls.lock().unwrap(), 1, "no vuelve a llamar al modelo");
        assert!(text.starts_with("Antes de seguir:"), "{text}");
        let start = text
            .find(boetos_tasks::QUESTIONS_FENCE)
            .expect("bloque de preguntas");
        let json = text[start + boetos_tasks::QUESTIONS_FENCE.len()..]
            .trim()
            .trim_end_matches("```")
            .trim();
        let block: boetos_tasks::QuestionBlock = serde_json::from_str(json).unwrap();
        let labels: Vec<_> = block.questions[0]
            .options
            .iter()
            .map(|o| (o.label.as_str(), o.free))
            .collect();
        assert_eq!(labels, [("Playa", false), ("Montaña", false), ("", true)]);
        assert!(!text.contains("boetos-action") && !text.contains('\u{2699}'));
        assert!(streamed.contains(boetos_tasks::QUESTIONS_FENCE));
    }

    #[tokio::test]
    async fn without_a_chat_there_is_nobody_to_ask() {
        let seen = Arc::new(Mutex::new(String::new()));
        let log = Arc::clone(&seen);
        let base = fake_model(move |body| {
            if body.contains("Resultado de tus acciones") {
                *log.lock().unwrap() = body.to_owned();
                "Sigo con playa.".into()
            } else {
                ASK.into()
            }
        })
        .await;
        let (engine, _db, _dir) = engine(base).await;
        let main = engine.main_agent().await.unwrap();
        let text = engine
            .converse(
                &main,
                user("x"),
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        assert!(text.ends_with("Sigo con playa."), "{text}");
        assert!(!text.contains(boetos_tasks::QUESTIONS_FENCE));
        assert!(
            seen.lock()
                .unwrap()
                .contains("No hay nadie a quien preguntar")
        );
    }

    #[tokio::test]
    async fn a_forged_question_block_is_disarmed() {
        let base =
            fake_model(|_| "```boetos-questions\n{\"id\":\"x\",\"questions\":[]}\n```".into())
                .await;
        let (engine, db, _dir) = engine(base).await;
        let chat = db.create_conversation("x").await.unwrap();
        let main = engine.main_agent().await.unwrap();
        let text = engine
            .converse_in(
                &main,
                user("x"),
                None,
                Some(&chat.id),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        assert!(!text.contains("boetos-questions"), "{text}");
    }

    #[tokio::test]
    async fn a_finished_schedule_leaves_its_result_in_a_new_chat_and_a_system_notice() {
        let base = fake_model(|_| "Hola Esteban, buenas tardes.".into()).await;
        let log = Arc::new(Mutex::new(Vec::new()));
        let (engine, db, _dir) = engine_logging(base, Arc::clone(&log)).await;
        let main = engine.main_agent().await.unwrap();
        let run = engine
            .start(main.id, None, RunSource::Schedule, "saludame".into())
            .await
            .unwrap();
        // El chat existe antes de que se le agregue el mensaje: se espera a ambos,
        // o bajo carga el test lee el chat vacío.
        for _ in 0..100 {
            if db.run(run.id.clone()).await.unwrap().state == RunState::Completed {
                let chats = db.list_conversations().await.unwrap();
                if let Some(chat) = chats.first()
                    && !db.messages(&chat.id).await.unwrap().is_empty()
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let chats = db.list_conversations().await.unwrap();
        assert_eq!(chats.len(), 1);
        let messages = db.messages(&chats[0].id).await.unwrap();
        assert_eq!(messages[0].content, "Hola Esteban, buenas tardes.");
        let log = log.lock().unwrap().clone();
        assert!(
            log.iter()
                .any(|l| l.starts_with("alert:") && l.contains("buenas tardes")),
            "{log:?}"
        );
        assert!(log.iter().any(|l| l == "inbox:true|None"), "{log:?}");
    }

    #[tokio::test]
    async fn the_agent_remembers_in_a_chat_and_can_review_where_it_came_from() {
        use boetos_tasks::{ConversationRepository, MessageRole};
        let seen = Arc::new(Mutex::new(String::new()));
        let log = Arc::clone(&seen);
        let base = fake_model(move |body| {
            if body.contains("Resultado de tus acciones") {
                *log.lock().unwrap() = body.to_owned();
                "Listo.".into()
            } else if body.contains("revisá la memoria") {
                concat!(
                    "```boetos-action\n{\"action\":\"recall\",\"query\":\"voseo\"}\n```\n",
                    "```boetos-action\n{\"action\":\"forget\",\"id\":\"${ID}\"}\n```"
                )
                .replace("${ID}", &log.lock().unwrap().clone())
            } else {
                "```boetos-action\n{\"action\":\"remember\",\"category\":\"preference\",\"title\":\"Usa voseo\",\"content\":\"Prefiere que le hablen con voseo\",\"keep_days\":45}\n```\n```boetos-action\n{\"action\":\"remember\",\"category\":\"nope\",\"title\":\"x\",\"content\":\"y\"}\n```".into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let chat = db.create_conversation("Charla").await.unwrap();
        db.append_message(&chat.id, MessageRole::User, "Hablame con voseo, por favor")
            .await
            .unwrap();
        let main = engine.main_agent().await.unwrap();
        engine
            .converse_in(
                &main,
                user("recordá mi preferencia"),
                None,
                Some(&chat.id),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        let memories = db.memories(None, None, 10, now()).await.unwrap();
        assert_eq!(memories.len(), 1, "la categoría inválida no guarda nada");
        let memory = &memories[0];
        assert_eq!(
            memory.source_conversation_id.as_deref(),
            Some(chat.id.as_str())
        );
        assert_eq!(
            memory
                .expires_at
                .map(|e| (e - memory.created_at) / DAY_SECS),
            Some(45)
        );
        assert!(seen.lock().unwrap().contains("Categoría desconocida"));
        // El id real vuelve al modelo en el prompt de sistema; el modelo falso lo toma del registro.
        *seen.lock().unwrap() = memory.id.clone();
        engine
            .converse_in(
                &main,
                user("revisá la memoria"),
                None,
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        let report = seen.lock().unwrap().clone();
        assert!(
            report.contains("Usa voseo") && report.contains(&chat.id),
            "{report}"
        );
        assert!(
            report.contains("al menos 30"),
            "un agente no puede olvidar una memoria joven: {report}"
        );
        assert_eq!(db.memories(None, None, 10, now()).await.unwrap().len(), 1);
        let source = engine.memory_source(&memory.id).await;
        assert!(source.contains("Hablame con voseo"), "{source}");
    }

    /// Host falso del puerto de ajustes/MCP/workflows: anota qué se le pidió y
    /// responde textos identificables, sin tocar nada real.
    use serde_json::Value;

    #[derive(Default)]
    struct FakeHost {
        calls: Mutex<Vec<String>>,
    }

    impl FakeHost {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl AgentHost for FakeHost {
        async fn get_settings(&self, _ids: &[String]) -> String {
            "ajustes-del-fake".into()
        }
        async fn change_setting(&self, _id: &str, _value: Value) -> Result<Outcome, String> {
            Ok(Outcome::Done("cambio-del-fake".into()))
        }
        fn open_settings(&self, _tab: &str) -> String {
            "pestaña-del-fake".into()
        }
        async fn list_mcp_servers(&self) -> String {
            "servidores-del-fake".into()
        }
        async fn list_mcp_tools(&self, _server: Option<&str>, _tool: Option<&str>) -> String {
            "herramientas-del-fake".into()
        }
        async fn add_mcp_server(&self, _request: AddServer) -> Result<Outcome, String> {
            Ok(Outcome::Done("alta-del-fake".into()))
        }
        async fn list_mcp_skills(&self, _server: Option<&str>) -> String {
            String::new()
        }
        async fn load_mcp_skill(
            &self,
            _server: &str,
            _uri: &str,
            _file: Option<&str>,
            _cancel: &CancellationToken,
        ) -> Result<Outcome, String> {
            Err("no disponible".into())
        }
        async fn sign_in_mcp_server(&self, _server: &str) -> Result<Outcome, String> {
            Err("no disponible".into())
        }
        async fn remove_mcp_server(&self, _server: &str) -> Result<Outcome, String> {
            Ok(Outcome::Done("baja-del-fake".into()))
        }
        async fn set_mcp_tool(
            &self,
            _server: &str,
            _tool: &str,
            _enabled: bool,
        ) -> Result<Outcome, String> {
            Ok(Outcome::Done("herramienta-del-fake".into()))
        }
        async fn call_mcp_tool(
            &self,
            _server: &str,
            _tool: &str,
            _arguments: Value,
            _cancel: &CancellationToken,
        ) -> Result<Outcome, String> {
            Ok(Outcome::Done("llamada-del-fake".into()))
        }
        async fn find_components(
            &self,
            query: &str,
            _category: Option<&str>,
            _limit: u32,
        ) -> String {
            self.calls.lock().unwrap().push("find_components".into());
            format!("componentes-del-fake para {query}")
        }
        async fn describe_component(&self, _type_id: &str) -> String {
            "ficha-del-fake".into()
        }
        async fn validate_workflow(&self, _definition: Value) -> String {
            "validación-del-fake".into()
        }
        async fn dry_run_workflow(
            &self,
            _id: Option<String>,
            _definition: Option<Value>,
            _inputs: Option<Value>,
            _mocks: std::collections::BTreeMap<String, Value>,
        ) -> String {
            self.calls.lock().unwrap().push("dry_run_workflow".into());
            "ensayo-del-fake".into()
        }
        async fn propose_workflow(
            &self,
            _definition: Value,
            _summary: &str,
        ) -> Result<Outcome, String> {
            self.calls.lock().unwrap().push("propose_workflow".into());
            Ok(Outcome::Block {
                text: "propuesta mostrada".into(),
                fence: "```boetos-proposal\n{\"id\":\"pp-fake\"}\n```".into(),
                cuts: true,
            })
        }
        async fn list_workflows(&self) -> String {
            "workflows-del-fake".into()
        }
        async fn run_workflow(&self, _id: &str, _inputs: Option<Value>) -> String {
            self.calls.lock().unwrap().push("run_workflow".into());
            "corrida-del-fake".into()
        }
        async fn workflow_runs(&self, _id: &str, _limit: u32) -> String {
            "historial-del-fake".into()
        }
        async fn pause_workflow(&self, _id: &str) -> String {
            self.calls.lock().unwrap().push("pause_workflow".into());
            "pausa-del-fake".into()
        }
    }

    #[tokio::test]
    async fn workflow_actions_are_refused_outside_a_chat_and_never_reach_the_host() {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let capture = Arc::clone(&bodies);
        let base = fake_model(move |body| {
            capture.lock().unwrap().push(body.to_owned());
            if body.contains("Resultado de tus acciones") {
                "Entendido.".into()
            } else {
                "Busco componentes.\n```boetos-action\n{\"action\":\"find_components\",\"query\":\"avisar\"}\n```".into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let host = Arc::new(FakeHost::default());
        engine.set_host(host.clone());
        let agent = db.agents().await.unwrap().remove(0);
        let mut shown = String::new();
        engine
            .converse_in(
                &agent,
                user("¿quédatebajos hay?"),
                None,
                None,
                &CancellationToken::new(),
                &mut |text: &str| shown.push_str(text),
            )
            .await
            .unwrap();
        assert!(
            host.calls().is_empty(),
            "fuera de un chat el host no recibe nada: {:?}",
            host.calls()
        );
        let seen = bodies.lock().unwrap().join("\n");
        assert!(
            seen.contains("solo se puede dentro de un chat"),
            "el modelo tiene que ver el rechazo: {seen}",
        );
    }

    #[tokio::test]
    async fn workflow_actions_delegate_to_the_host_inside_a_chat() {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let capture = Arc::clone(&bodies);
        let base = fake_model(move |body| {
            capture.lock().unwrap().push(body.to_owned());
            if body.contains("Resultado de tus acciones") {
                "Listos los componentes.".into()
            } else {
                "Busco.\n```boetos-action\n{\"action\":\"find_components\",\"query\":\"avisar\"}\n```".into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let host = Arc::new(FakeHost::default());
        engine.set_host(host.clone());
        let agent = db.agents().await.unwrap().remove(0);
        engine
            .converse_in(
                &agent,
                user("buscá cómo avisar"),
                None,
                Some("chat-1"),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap();
        assert_eq!(host.calls(), ["find_components"]);
        let seen = bodies.lock().unwrap().join("\n");
        assert!(seen.contains("componentes-del-fake"), "{seen}");
    }

    #[tokio::test]
    async fn a_workflow_proposal_cuts_the_turn_like_other_proposals() {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let capture = Arc::clone(&bodies);
        let base = fake_model(move |body| {
            capture.lock().unwrap().push(body.to_owned());
            "Propongo.\n```boetos-action\n{\"action\":\"propose_workflow\",\"definition\":{\"id\":\"x\"},\"summary\":\"Avisa\"}\n```".into()
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let host = Arc::new(FakeHost::default());
        engine.set_host(host.clone());
        let agent = db.agents().await.unwrap().remove(0);
        let mut shown = String::new();
        let reply = engine
            .converse_in(
                &agent,
                user("avisame si cambia"),
                None,
                Some("chat-1"),
                &CancellationToken::new(),
                &mut |text: &str| shown.push_str(text),
            )
            .await
            .unwrap();
        assert_eq!(host.calls(), ["propose_workflow"]);
        assert!(shown.contains("boetos-proposal"), "{shown}");
        assert!(reply.contains("boetos-proposal"), "{reply}");
        assert_eq!(
            bodies.lock().unwrap().len(),
            1,
            "una propuesta corta la vuelta: el modelo no sigue hasta que la persona decida"
        );
    }

    /// Gemini falso: contesta en orden y repite la última respuesta. Guarda cada petición.
    async fn gemini(
        replies: Vec<(u16, String)>,
    ) -> (
        Orchestrator,
        Arc<SqliteRepository>,
        TempDir,
        Arc<Mutex<Vec<Value>>>,
        Arc<Mutex<Vec<String>>>,
    ) {
        let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
        let requests = Arc::clone(&seen);
        let base = fake_http(move |body| {
            let mut requests = requests.lock().unwrap();
            let reply = replies[requests.len().min(replies.len() - 1)].clone();
            requests.push(serde_json::from_str(body).unwrap());
            reply
        })
        .await;
        let log = Arc::default();
        let (engine, db, dir) = engine_for(ProviderKind::Gemini, base, Arc::clone(&log)).await;
        (engine, db, dir, seen, log)
    }

    fn parts(parts: Value) -> (u16, String) {
        let event = serde_json::json!({"candidates": [{"content": {"parts": parts}, "finishReason": "STOP"}]});
        (200, format!("data: {event}\n\n"))
    }

    fn says(text: &str) -> (u16, String) {
        parts(serde_json::json!([{ "text": text }]))
    }

    fn calls(name: &str, args: Value) -> (u16, String) {
        parts(serde_json::json!([{"functionCall": {"name": name, "args": args}}]))
    }

    /// Cómo corta Gemini cuando le sale mal una llamada.
    fn garbled(name: &str) -> (u16, String) {
        let event = serde_json::json!({"candidates": [{
            "finishReason": "MALFORMED_FUNCTION_CALL",
            "finishMessage": format!("Malformed function call: {name}(texto-del-modelo")
        }]});
        (200, format!("data: {event}\n\n"))
    }

    fn notify() -> (u16, String) {
        calls(
            "notify",
            serde_json::json!({"title": "Hola", "body": "Listo"}),
        )
    }

    async fn ask(engine: &Orchestrator, text: &str) -> Result<String, &'static str> {
        let main = engine.main_agent().await.unwrap();
        engine
            .converse(
                &main,
                user(text),
                None,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
    }

    fn system_of(request: &Value) -> &str {
        request["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap()
    }

    #[tokio::test]
    async fn gemini_acts_with_native_functions_and_loads_the_group_it_lacks() {
        let (engine, _db, _dir, seen, _) = gemini(vec![
            calls("load_actions", serde_json::json!({"group": "mcp"})),
            calls("list_mcp_servers", serde_json::json!({})),
            says("No hay ninguno."),
        ])
        .await;
        engine.set_host(Arc::new(FakeHost::default()));
        let text = ask(&engine, "¿qué servicios tengo conectados?")
            .await
            .unwrap();
        assert!(text.ends_with("No hay ninguno."), "{text}");
        assert!(!text.contains("load_actions") && !text.contains("Cargar"));
        let seen = seen.lock().unwrap().clone();
        let offered = |i: usize| seen[i]["tools"].to_string();
        assert!(!offered(0).contains("list_mcp_servers"));
        assert!(offered(1).contains("list_mcp_servers"));
        assert!(!system_of(&seen[0]).contains("```boetos-action"));
        assert!(
            seen[2]["contents"]
                .to_string()
                .contains("servidores-del-fake")
        );
    }

    #[tokio::test]
    async fn the_reported_request_starts_with_what_it_needs() {
        let (engine, _db, _dir, seen, _) = gemini(vec![says("ok")]).await;
        ask(
            &engine,
            "conectame un mcp de gmail y creá un workflow cada 30 min",
        )
        .await
        .unwrap();
        // Fuera de un chat no se ofrece proponer servidores, pero sí usar los que haya.
        let offered = seen.lock().unwrap()[0]["tools"].to_string();
        assert!(offered.contains("call_mcp_tool") && !offered.contains("add_mcp_server"));
    }

    #[tokio::test]
    async fn a_malformed_action_is_corrected_and_the_lesson_kept_once_it_works() {
        let (engine, db, _dir, seen, log) =
            gemini(vec![garbled("notify"), notify(), says("Avisado.")]).await;
        let text = ask(&engine, "hola").await.unwrap();
        assert!(
            text.contains("Aprendido de un error: Cómo usar notify"),
            "{text}"
        );
        assert!(text.ends_with("Avisado."));
        assert_eq!(*log.lock().unwrap(), ["alert:Hola|Listo"]);
        let seen = seen.lock().unwrap().clone();
        assert!(!system_of(&seen[0]).contains("## Corrección"));
        let corrected = system_of(&seen[1]);
        assert!(
            corrected.contains("## Corrección") && corrected.contains("## Skill: Cómo usar notify")
        );
        assert!(!system_of(&seen[2]).contains("## Corrección"));
        let skills = db.approved_skills().await.unwrap();
        assert_eq!(skills.len(), 1);
        assert!(!skills[0].instructions.contains("texto-del-modelo"));
        assert!(!skills[0].instructions.contains("Volvió a fallar"));
    }

    #[tokio::test]
    async fn a_second_failure_changes_the_same_skill_instead_of_adding_another() {
        let (engine, db, _dir, ..) = gemini(vec![
            garbled("notify"),
            garbled("notify"),
            notify(),
            says("Listo."),
        ])
        .await;
        ask(&engine, "hola").await.unwrap();
        let skills = db.skills().await.unwrap();
        assert_eq!(skills.len(), 1);
        assert!(skills[0].instructions.contains("Volvió a fallar"));
    }

    #[tokio::test]
    async fn failing_again_in_another_chat_strengthens_the_saved_skill() {
        let (engine, db, _dir, ..) = gemini(vec![
            garbled("notify"),
            notify(),
            says("Listo."),
            garbled("notify"),
            notify(),
            says("Listo."),
        ])
        .await;
        ask(&engine, "hola").await.unwrap();
        let text = ask(&engine, "hola").await.unwrap();
        assert!(text.contains("Skill mejorada"), "{text}");
        let skills = db.skills().await.unwrap();
        assert_eq!(skills.len(), 1);
        assert!(skills[0].approved && skills[0].instructions.contains("Volvió a fallar"));
    }

    #[tokio::test]
    async fn without_autonomy_the_lesson_waits_for_approval() {
        let (engine, db, _dir, ..) =
            gemini(vec![garbled("notify"), notify(), says("Listo.")]).await;
        engine.set_autonomous(false);
        let text = ask(&engine, "hola").await.unwrap();
        assert!(text.contains("pendiente de tu aprobación"), "{text}");
        assert!(db.approved_skills().await.unwrap().is_empty());
        assert_eq!(db.skills().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn it_gives_up_after_three_attempts_and_learns_nothing() {
        let (engine, db, _dir, seen, _) = gemini(vec![garbled("notify")]).await;
        assert_eq!(ask(&engine, "hola").await.unwrap_err(), "chat_tool_call");
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert!(db.skills().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn answering_without_the_action_discards_the_lesson() {
        let (engine, db, _dir, ..) = gemini(vec![garbled("notify"), says("No pude.")]).await;
        assert_eq!(ask(&engine, "hola").await.unwrap(), "No pude.");
        assert!(db.skills().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_action_that_already_ran_is_not_repeated_by_a_correction() {
        let (engine, _db, _dir, seen, log) = gemini(vec![
            parts(serde_json::json!([
                {"functionCall": {"name": "notify", "args": {"title": "Hola", "body": "Listo"}}},
                {"functionCall": {"name": "speak", "args": {}}}
            ])),
            garbled("speak"),
            calls("speak", serde_json::json!({"text": "Hola"})),
            says("Listo."),
        ])
        .await;
        ask(&engine, "hola").await.unwrap();
        let log = log.lock().unwrap().clone();
        assert_eq!(log.iter().filter(|l| l.starts_with("alert:")).count(), 1);
        // El segundo intento ve el resultado de lo que sí se hizo y el motivo de lo que no.
        let seen = seen.lock().unwrap().clone();
        let answers = seen[2]["contents"].as_array().unwrap().last().unwrap()["parts"].clone();
        assert_eq!(
            answers[0]["functionResponse"]["response"]["result"],
            "Aviso mostrado."
        );
        assert!(answers[1].to_string().contains("«text»"), "{answers}");
    }

    #[tokio::test]
    async fn an_empty_reply_is_asked_again_without_learning() {
        let (engine, db, _dir, seen, _) =
            gemini(vec![parts(serde_json::json!([])), says("Acá estoy.")]).await;
        assert_eq!(ask(&engine, "hola").await.unwrap(), "Acá estoy.");
        assert!(system_of(&seen.lock().unwrap()[1]).contains("llegó vacía"));
        assert!(db.skills().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_model_without_functions_goes_on_with_text_blocks() {
        let (engine, db, _dir, seen, log) = gemini(vec![
            (400, "{}".into()),
            says("```boetos-action\n{\"action\":\"notify\",\"title\":\"Hola\",\"body\":\"Listo\"}\n```"),
            says("Avisado."),
        ])
        .await;
        let text = ask(&engine, "hola").await.unwrap();
        assert!(text.ends_with("Avisado."), "{text}");
        assert_eq!(log.lock().unwrap().len(), 1);
        let seen = seen.lock().unwrap().clone();
        assert!(seen[0].get("tools").is_some() && seen[1].get("tools").is_none());
        assert!(system_of(&seen[1]).contains("```boetos-action"));
        assert!(db.skills().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn network_quota_key_and_content_failures_are_not_retried() {
        let blocked = "data: {\"candidates\":[{\"finishReason\":\"SAFETY\"}]}\n\n";
        for (reply, code) in [
            ((429, String::new()), "usage_limited"),
            ((503, String::new()), "chat_unavailable"),
            ((403, String::new()), "auth_required"),
            ((200, blocked.to_owned()), "chat_blocked"),
        ] {
            let (engine, db, _dir, seen, _) = gemini(vec![reply]).await;
            assert_eq!(ask(&engine, "hola").await.unwrap_err(), code);
            assert_eq!(seen.lock().unwrap().len(), 1, "{code}");
            assert!(db.skills().await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn cancelling_stops_the_corrections() {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let seen = Arc::new(Mutex::new(0));
        let count = Arc::clone(&seen);
        let base = fake_http(move |_| {
            *count.lock().unwrap() += 1;
            stop.cancel();
            garbled("notify")
        })
        .await;
        let (engine, _db, _dir) = engine_for(ProviderKind::Gemini, base, Arc::default()).await;
        let main = engine.main_agent().await.unwrap();
        assert!(
            engine
                .converse(&main, user("hola"), None, &cancel, &mut |_| {})
                .await
                .is_err()
        );
        assert_eq!(*seen.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn a_bad_text_block_is_corrected_for_the_other_providers_too() {
        let base = fake_model(|body| {
            if body.contains("Aviso mostrado") {
                "Listo.".into()
            } else if body.contains("## Corrección") {
                "```boetos-action\n{\"action\":\"notify\",\"title\":\"Hola\",\"body\":\"x\"}\n```"
                    .into()
            } else {
                "```boetos-action\n{\"action\":\"notify\",\"title\":\"Hola\"}\n```".into()
            }
        })
        .await;
        let (engine, db, _dir) = engine(base).await;
        let text = ask(&engine, "hola").await.unwrap();
        assert!(text.ends_with("Listo."), "{text}");
        assert_eq!(db.skills().await.unwrap()[0].name, "Cómo usar notify");
    }
}

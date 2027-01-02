//! Acceso desde el celular en la PC (ADR-0018): encenderlo, vincular y olvidar aparatos (solo
//! panel) y atender lo que un celular vinculado puede pedir sobre los chats.
//!
//! La llave privada de la PC vive en el almacén de credenciales del SO. Si está encendido y los
//! aparatos vinculados, en `<datos>/remote.json`.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use boetos_provider::CancellationToken;
use boetos_remote::{
    ChatCursor, ChatSummary, Device, DeviceStore, GoalSummary, MAX_FRAME, MessagePage, Network,
    Overview, PairingStatus, Progress, ProjectSummary, Reminder, RemoteHost, RemoteMessage,
    RemoteMessageStatus, Route, Server, ThemeSummary,
};
use boetos_tasks::{
    ApprovalLevel, Conversation, ConversationRepository, Message, MessageRole, MessageStatus,
    RepositoryError, SqliteRepository,
};
use boetos_tasks::{ChatImages, ImageError, ImageRef, with_images};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

use crate::{
    chat_ipc::{ChatService, Lease},
    contract::{
        CONVERSATION_MESSAGE_EVENT, PANEL_LABEL, REMOTE_CHANGED_EVENT, RemoteAction,
        RemoteDeviceView, RemoteLevelView, RemotePairingView, RemoteView,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    desktop_host::{DesktopHost, resolve_proposal},
    orchestrator::Orchestrator,
    shell,
    theme_ipc::ThemeService,
    themes::Theme,
};

type Reply<T> = Result<T, &'static str>;

const KEY_REFERENCE: &str = "remote-node-key";
const FILE: &str = "remote.json";
const TITLE_CHARS: usize = 60;
const MAX_CHATS: usize = 50;
const MAX_MESSAGES: usize = 40;
/// Presupuesto habitual de página, medido en JSON, antes de la cabecera.
const MAX_HISTORY_BYTES: usize = 256 * 1024;
/// Deja espacio para el sobre JSON de `Messages`.
const PAGE_HEADER_BYTES: usize = 128;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    devices: Vec<Device>,
    /// Chats a los que un teléfono les cambió el nivel; queda aunque se lo olvide.
    #[serde(default)]
    levels: Vec<PhoneLevel>,
}

/// El nivel que un teléfono le puso a un chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PhoneLevel {
    chat: String,
    level: String,
    /// Nombre del aparato cuando lo hizo.
    device: String,
}

/// Lo que puso en marcha cada teléfono, para poder detenerlo al olvidarlo.
#[derive(Default)]
struct Phones(Mutex<HashMap<String, CancellationToken>>);

impl Phones {
    /// El token del que cuelga todo lo de `device`. El de uno olvidado llega ya cancelado, así
    /// que un pedido que venía en camino no arranca.
    fn token(&self, device: &str, new: impl FnOnce() -> CancellationToken) -> CancellationToken {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(device.to_owned()).or_insert_with(new).clone()
    }

    fn forget(&self, device: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(device.to_owned()).or_default().cancel();
    }

    fn pair(&self, device: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(device);
    }
}

/// Deja anotado el nivel que `device` puso en `chat`; uno Semiautomático borra la anotación.
fn note_level(store: &FileStore, device: &str, chat: &str, level: &str) {
    let noted = store.update(|saved| {
        saved.levels.retain(|entry| entry.chat != chat);
        if level != ApprovalLevel::SemiAutomatic.as_str() {
            let device = saved.devices.iter().find(|d| d.id == device);
            saved.levels.push(PhoneLevel {
                chat: chat.to_owned(),
                level: level.to_owned(),
                device: device.map(|d| d.name.clone()).unwrap_or_default(),
            });
        }
    });
    if let Err(error) = noted {
        log_warn!("acceso remoto: no se anotó el nivel: {error}");
    }
}

/// `remote.json`, con escritura atómica.
struct FileStore {
    file: PathBuf,
    saved: Mutex<Saved>,
}

impl FileStore {
    /// Un archivo ilegible deja el acceso apagado y sin aparatos.
    fn open(file: PathBuf) -> Self {
        let saved = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log_warn!("acceso remoto: {FILE} ilegible: {error}");
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        Self {
            file,
            saved: Mutex::new(saved),
        }
    }

    fn read(&self) -> Saved {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn update(&self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        let mut next = saved.clone();
        change(&mut next);
        let bytes = serde_json::to_vec_pretty(&next).map_err(|error| error.to_string())?;
        let temporary = self.file.with_extension("tmp");
        std::fs::write(&temporary, bytes)
            .and_then(|()| std::fs::rename(&temporary, &self.file))
            .map_err(|error| error.to_string())?;
        *saved = next;
        Ok(())
    }
}

impl DeviceStore for FileStore {
    fn save(&self, devices: &[Device]) -> Result<(), String> {
        self.update(|saved| saved.devices = devices.to_vec())
    }
}

/// Referencia de la llave. Con datos redirigidos (`BOETOS_DATA_DIR`) es otra, para que una
/// prueba no use ni reemplace la llave real.
pub(crate) fn key_reference(name: &str, redirected: Option<&Path>) -> String {
    match redirected {
        None => name.to_owned(),
        Some(dir) => {
            let digest = Sha256::digest(dir.to_string_lossy().as_bytes());
            let suffix: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
            format!("{name}-{suffix}")
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

/// La llave de esta PC; la crea la primera vez. Una guardada que no se entiende es un error: con
/// otra, los celulares vinculados dejarían de encontrarla sin aviso.
pub(crate) fn node_key(store: &CredentialStore, reference: &str) -> Reply<[u8; 32]> {
    match store.get(reference).map_err(|_| "credentials")? {
        Some(secret) => unhex(secret.expose()).ok_or("credentials"),
        None => {
            let secret = boetos_remote::new_secret();
            store
                .set(reference, &hex(&secret))
                .map_err(|_| "credentials")?;
            Ok(secret)
        }
    }
}

fn storage<E>(_: E) -> String {
    "storage".to_owned()
}

fn summary(chat: Conversation) -> ChatSummary {
    ChatSummary {
        id: chat.id,
        title: chat.title,
        approval: chat.approval.as_str().to_owned(),
        project: chat.project_id.unwrap_or_default(),
    }
}

/// Crea un chat remoto con su título, nivel y proyecto (vacío significa ninguno).
/// Devuelve el chat y si el nivel difiere del predeterminado, o un código remoto de error.
async fn create_chat(
    db: &SqliteRepository,
    title: &str,
    approval: &str,
    project: &str,
) -> Result<(ChatSummary, bool), String> {
    let title: String = title.trim().chars().take(TITLE_CHARS).collect();
    let approval = ApprovalLevel::parse(approval).ok_or("invalid_input")?;
    let project = (!project.is_empty()).then(|| project.to_owned());
    let (chat, changed) = db
        .create_configured_conversation(&title, approval, project)
        .await
        .map_err(|error| match error {
            RepositoryError::NotFound => "not_found",
            RepositoryError::InvalidInput => "invalid_input",
            _ => "storage",
        })?;
    Ok((summary(chat), changed))
}

/// Cambia nivel y proyecto de un chat; lo que venga en `None` queda igual.
async fn configure_chat(
    db: &dyn ConversationRepository,
    chat: &str,
    approval: Option<String>,
    project: Option<String>,
) -> Result<ChatSummary, String> {
    let mut found = db
        .list_conversations()
        .await
        .map_err(storage)?
        .into_iter()
        .find(|c| c.id == chat)
        .ok_or("not_found")?;
    if let Some(level) = approval {
        let level = ApprovalLevel::parse(&level).ok_or("invalid_input")?;
        found = db
            .set_conversation_approval(chat, level)
            .await
            .map_err(storage)?;
    }
    if let Some(project) = project {
        let project = Some(project).filter(|id| !id.is_empty());
        found = db
            .set_conversation_project(chat, project)
            .await
            .map_err(|_| "not_found")?;
    }
    Ok(summary(found))
}

/// Lo que viaja del tema: colores, saludo y dibujo; no el resto del manifiesto.
fn theme_summary(theme: Theme) -> Result<ThemeSummary, String> {
    let palette = serde_json::to_value(&theme.manifest.palette).map_err(storage)?;
    Ok(ThemeSummary {
        id: theme.id,
        palette: serde_json::from_value(palette).map_err(storage)?,
        greeting: theme.manifest.greeting,
        svg: theme.svg,
    })
}

/// Los bloques de un tipo dentro de un mensaje.
fn blocks(content: &str, kind: &str) -> Vec<serde_json::Value> {
    content
        .split(&format!("```boetos-{kind}\n"))
        .skip(1)
        .filter_map(|rest| serde_json::from_str(rest.lines().next()?).ok())
        .collect()
}

/// Lo que hay que saber de una tarjeta antes de decidirla desde el celular: si se puede, y si
/// al hacerlo queda otra del mismo mensaje sin decidir. Se aprueban desde el celular las
/// acciones y las llamadas a herramientas; lo que pide claves, cambia ajustes, suma
/// capacidades o queda «siempre» se decide en la PC.
fn phone_card(messages: &[Message], card: &str, decision: &str) -> Result<bool, String> {
    let resolved: Vec<String> = messages
        .iter()
        .filter(|m| m.role == MessageRole::User)
        .flat_map(|m| blocks(&m.content, "resolution"))
        .filter_map(|block| block["proposal"].as_str().map(str::to_owned))
        .collect();
    let (message, block) = messages
        .iter()
        .filter(|m| m.role == MessageRole::Assistant)
        .find_map(|m| {
            let block = blocks(&m.content, "proposal")
                .into_iter()
                .find(|b| b["id"] == card)?;
            Some((m, block))
        })
        .ok_or("not_found")?;
    let offered = block["buttons"]
        .as_array()
        .is_some_and(|buttons| buttons.iter().any(|b| b == decision));
    let allowed = matches!(block["kind"].as_str(), Some("action" | "mcp_call"))
        && block["secrets"].as_array().is_none_or(Vec::is_empty)
        && matches!(decision, "once" | "reject");
    if !offered || !allowed {
        return Err("on_computer".into());
    }
    if resolved.iter().any(|id| id == card) {
        return Err("expired".into());
    }
    Ok(blocks(&message.content, "proposal")
        .into_iter()
        .any(|other| {
            other["id"]
                .as_str()
                .is_some_and(|id| id != card && !resolved.iter().any(|done| done == id))
        }))
}

/// Proyecta el mensaje persistido al teléfono, sin el detalle técnico del proveedor.
fn remote_message(message: Message) -> RemoteMessage {
    RemoteMessage {
        id: message.id,
        chat: message.conversation_id,
        role: match message.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
        }
        .into(),
        content: message.content,
        ordinal: message.ordinal,
        status: match message.status {
            MessageStatus::Complete => RemoteMessageStatus::Complete,
            MessageStatus::Stopped => RemoteMessageStatus::Stopped,
            MessageStatus::Failed => RemoteMessageStatus::Failed,
        },
        error_code: message.error_code,
    }
}

/// Recorta los mensajes en el orden de lectura y presenta el resultado en orden cronológico.
/// Un mensaje mayor que el presupuesto normal viaja solo; si ni siquiera cabe en la trama,
/// devuelve `message_too_large` en vez de saltarlo o dejar un cursor que no avance.
fn page(messages: Vec<Message>, forwards: bool, responding: bool) -> Result<MessagePage, String> {
    let total = messages.len();
    let mut bytes = PAGE_HEADER_BYTES;
    let mut kept = Vec::new();
    for message in messages.into_iter().take(MAX_MESSAGES).map(remote_message) {
        let size = serde_json::to_vec(&message).map_err(storage)?.len() + 1;
        if !kept.is_empty() && bytes + size > MAX_HISTORY_BYTES {
            break;
        }
        if bytes + size > MAX_FRAME {
            return Err("message_too_large".into());
        }
        bytes += size;
        kept.push(message);
    }
    if !forwards {
        kept.reverse();
    }
    Ok(MessagePage {
        more: kept.len() < total,
        messages: kept,
        responding,
    })
}

struct Host {
    app: AppHandle,
    db: Arc<SqliteRepository>,
    store: Arc<FileStore>,
    phones: Phones,
}

impl Host {
    /// El token de lo que pide `device` (ver [`Phones::token`]).
    fn phone(&self, device: &str) -> CancellationToken {
        let orchestrator = self.app.state::<Orchestrator>();
        self.phones.token(device, || orchestrator.token())
    }

    /// Pide la respuesta de un chat ya reservado, avisando los tramos.
    async fn answer(
        &self,
        orchestrator: &Orchestrator,
        lease: Lease<'_>,
        progress: &mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        let service = self.app.state::<ChatService>();
        let reply = service
            .answer(&self.app, orchestrator, lease, None, &|fragment| {
                if !fragment.text.is_empty() {
                    let _ = progress.send(Progress::Text(fragment.text));
                }
            })
            .await?;
        Ok(remote_message(reply))
    }

    /// Guarda la decisión de una tarjeta y la confirma; `storage` si no se pudo guardar.
    async fn write(
        &self,
        chat: &str,
        text: &str,
        progress: &mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        let message = self
            .db
            .append_message(chat, MessageRole::User, text)
            .await
            .map_err(storage)?;
        Ok(self.accept(message, true, progress))
    }

    /// Confirma que la PC guardó `message`. Emite al panel solo las inserciones nuevas.
    fn accept(
        &self,
        message: Message,
        inserted: bool,
        progress: &mpsc::UnboundedSender<Progress>,
    ) -> RemoteMessage {
        if inserted {
            shell::report(self.app.emit_to(
                PANEL_LABEL,
                CONVERSATION_MESSAGE_EVENT,
                message.clone(),
            ));
        }
        // Que el celular ya no esté escuchando no detiene la respuesta.
        let message = remote_message(message);
        let _ = progress.send(Progress::Accepted(message.clone()));
        message
    }
}

#[async_trait]
impl RemoteHost for Host {
    /// Devuelve los chats por actividad, su siguiente cursor y las reservas del panel o móvil.
    async fn chats(&self, after: Option<ChatCursor>) -> Result<Overview, String> {
        let after = after.map(|cursor| (cursor.activity, cursor.created_at, cursor.id));
        let mut chats = self
            .db
            .conversations_by_activity(after, MAX_CHATS + 1)
            .await
            .map_err(storage)?;
        let next = if chats.len() > MAX_CHATS {
            chats.pop();
            chats.last().map(|(chat, activity)| ChatCursor {
                activity: *activity,
                created_at: chat.created_at.clone(),
                id: chat.id.clone(),
            })
        } else {
            None
        };
        let projects = self.db.projects().await.map_err(storage)?;
        Ok(Overview {
            chats: chats.into_iter().map(|(chat, _)| summary(chat)).collect(),
            projects: projects
                .into_iter()
                .map(|p| ProjectSummary {
                    id: p.id,
                    name: p.name,
                })
                .collect(),
            default_approval: self
                .db
                .default_approval()
                .await
                .map_err(storage)?
                .as_str()
                .to_owned(),
            next,
            responding: self.app.state::<ChatService>().responding(),
        })
    }

    async fn theme(&self) -> Result<ThemeSummary, String> {
        let theme = self.app.state::<ThemeService>().current();
        theme_summary(theme.ok_or("storage")?)
    }

    async fn reminders(&self) -> Result<Vec<Reminder>, String> {
        let open = self.app.state::<Orchestrator>().reminders().await?;
        Ok(open
            .into_iter()
            .map(|r| Reminder {
                id: r.id,
                text: r.text,
                at: r.at,
                lost: r.lost,
            })
            .collect())
    }

    async fn remove_reminder(&self, id: u32) -> Result<(), String> {
        Ok(self.app.state::<Orchestrator>().remove_reminder(id).await?)
    }

    /// Valida y crea el chat configurado; anota el nivel si difiere del predeterminado.
    async fn create(
        &self,
        device: &str,
        title: String,
        approval: String,
        project: String,
    ) -> Result<ChatSummary, String> {
        let (chat, changed) = create_chat(&self.db, &title, &approval, &project).await?;
        if changed {
            note_level(&self.store, device, &chat.id, &chat.approval);
            self.changed();
        }
        Ok(chat)
    }

    async fn configure(
        &self,
        device: &str,
        chat: &str,
        approval: Option<String>,
        project: Option<String>,
    ) -> Result<ChatSummary, String> {
        let changes_level = approval.is_some();
        let found = configure_chat(self.db.as_ref(), chat, approval, project).await?;
        if changes_level {
            note_level(&self.store, device, chat, &found.approval);
            self.changed();
        }
        Ok(found)
    }

    /// Lee una página por ordinal. Toma la reserva antes de leer SQLite: si ya terminó
    /// la respuesta, la lectura incluye lo que se guardó antes de soltarla.
    async fn messages(
        &self,
        chat: &str,
        before: Option<u32>,
        after: Option<u32>,
    ) -> Result<MessagePage, String> {
        let responding = self.app.state::<ChatService>().is_responding(chat);
        let messages = self
            .db
            .message_page(chat, before, after, MAX_MESSAGES + 1)
            .await
            .map_err(|failure| {
                if matches!(failure, RepositoryError::NotFound) {
                    "not_found".to_owned()
                } else {
                    storage(failure)
                }
            })?;
        page(messages, after.is_some(), responding)
    }

    /// Reserva el chat y guarda el mensaje con el UUID del intento y su dispositivo.
    /// Si ya estaba guardado lo confirma sin volver a llamar al proveedor; propaga los
    /// códigos de validación, reserva, persistencia o respuesta al teléfono.
    async fn send(
        &self,
        device: String,
        chat: String,
        text: String,
        request_id: String,
        images: Vec<String>,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        let request_id = uuid::Uuid::parse_str(&request_id).map_err(|_| "invalid_input")?;
        let service = self.app.state::<ChatService>();
        let orchestrator = self.app.state::<Orchestrator>();
        if !images.is_empty() && service.vision().await? == Some(false) {
            return Err("no_vision".into());
        }
        // Primero la reserva: en un chat ocupado no se guarda nada.
        let lease = service.claim_under(&self.phone(&device), &chat)?;
        let store = orchestrator.chat_images();
        let saved = match (&store, images.is_empty()) {
            (_, true) => Vec::new(),
            (None, false) => return Err("storage".into()),
            (Some(store), false) => save_images(Arc::clone(store), &chat, images).await?,
        };
        let text = if saved.is_empty() {
            text
        } else {
            with_images(&text, saved.clone())
        };
        let key = Sha256::digest(format!("{device}:{request_id}").as_bytes());
        let message = self
            .db
            .append_phone_message(&chat, format!("phone:{}", hex(&key)), &text)
            .await;
        // Lo guardado para un envío que no crea mensaje no queda en disco.
        if let Some(store) = &store
            && !matches!(message, Ok((_, true)))
        {
            store.discard(&chat, &saved);
        }
        let (message, inserted) = message.map_err(|error| match error {
            RepositoryError::NotFound => "not_found",
            RepositoryError::RequestConflict => "invalid_input",
            _ => "storage",
        })?;
        let message = self.accept(message, inserted, &progress);
        if !inserted {
            return Ok(message);
        }
        self.answer(&orchestrator, lease, &progress).await
    }

    async fn resolve(
        &self,
        device: String,
        chat: String,
        card: String,
        decision: String,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        let service = self.app.state::<ChatService>();
        let orchestrator = self.app.state::<Orchestrator>();
        let lease = service.claim_under(&self.phone(&device), &chat)?;
        let messages = self.db.messages(&chat).await.map_err(|_| "not_found")?;
        let waiting = phone_card(&messages, &card, &decision)?;
        let desktop = self.app.state::<Arc<DesktopHost>>();
        let result = resolve_proposal(
            &desktop,
            &orchestrator,
            &chat,
            card.clone(),
            decision.clone(),
            &BTreeMap::new(),
            false,
            Some(lease.token()),
        )
        .await?;
        // El mismo mensaje que guarda el panel: sin comillas invertidas que cierren el bloque.
        let resolution = serde_json::json!({
            "proposal": card, "decision": decision, "ok": result.ok, "text": result.text,
            "stopped": result.stopped,
        })
        .to_string()
        .replace('`', "\\u0060");
        let message = self
            .write(
                &chat,
                &format!("```boetos-resolution\n{resolution}\n```"),
                &progress,
            )
            .await?;
        // Detenido: la persona no quiere que siga.
        if waiting || result.stopped {
            return Ok(message);
        }
        self.answer(&orchestrator, lease, &progress).await
    }

    async fn cancel(&self, chat: &str) -> Result<(), String> {
        self.app.state::<ChatService>().cancel(chat);
        self.app.state::<Orchestrator>().stop_commands(chat);
        Ok(())
    }

    async fn goal(
        &self,
        device: &str,
        chat: &str,
        action: Option<&str>,
    ) -> Result<Option<GoalSummary>, String> {
        if let Some(action) = action {
            crate::goal::control(&self.app, chat, action, self.phone(device)).await?;
        }
        let goal = self.db.goal(chat).await.map_err(|_| "storage")?;
        Ok(goal.map(|goal| GoalSummary {
            state: goal.state.as_str().into(),
            text: goal.text,
            turns: goal.turns,
            max_turns: goal.max_turns,
            note: goal.note,
        }))
    }

    fn paired(&self, device: &str) {
        self.phones.pair(device);
    }

    fn forgotten(&self, device: &str) {
        self.phones.forget(device);
        log_info!("acceso remoto: teléfono olvidado; se detiene lo que dejó en marcha");
    }

    fn changed(&self) {
        shell::report(self.app.emit_to(PANEL_LABEL, REMOTE_CHANGED_EVENT, ()));
    }

    fn route(&self, device: &str, route: Route) {
        let route = match route {
            Route::Direct => "directa",
            Route::Relay => "por relay",
        };
        log_info!("acceso remoto: teléfono {device} conectado, ruta {route}");
    }
}

/// Estado del módulo.
pub struct RemoteService {
    store: Arc<FileStore>,
    credentials: Arc<CredentialStore>,
    reference: String,
    host: Arc<Host>,
    server: AsyncMutex<Option<Server>>,
}

/// Registra el servicio y, si estaba encendido, abre la red sin demorar el arranque.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let data = crate::data_dir::resolve(app)?;
    let redirected = std::env::var_os(crate::data_dir::ENV_VAR)
        .filter(|dir| !dir.is_empty())
        .map(|_| data.as_path());
    let store = Arc::new(FileStore::open(data.join(FILE)));
    let service = RemoteService {
        store: Arc::clone(&store),
        credentials: app.state::<DesktopCredentials>().store(),
        reference: key_reference(KEY_REFERENCE, redirected),
        host: Arc::new(Host {
            app: app.clone(),
            db,
            store,
            phones: Phones::default(),
        }),
        server: AsyncMutex::new(None),
    };
    let enabled = service.store.read().enabled;
    app.manage(service);
    if enabled {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let service = app.state::<RemoteService>();
            if let Err(code) = service.start().await {
                log_warn!("acceso remoto: no se pudo encender ({code})");
            }
            service.host.changed();
        });
    }
    Ok(())
}

impl RemoteService {
    async fn start(&self) -> Reply<()> {
        let mut server = self.server.lock().await;
        if server.is_some() {
            return Ok(());
        }
        let (credentials, reference) = (Arc::clone(&self.credentials), self.reference.clone());
        let secret =
            tauri::async_runtime::spawn_blocking(move || node_key(&credentials, &reference))
                .await
                .map_err(|_| "unavailable")??;
        let started = Server::start(
            &secret,
            Network::Internet,
            self.host.clone(),
            self.store.clone(),
            self.store.read().devices,
        )
        .await
        .map_err(|error| {
            log_warn!("acceso remoto: {error}");
            "unavailable"
        })?;
        *server = Some(started);
        log_info!("acceso remoto: encendido");
        Ok(())
    }

    /// Cierra la red y las conexiones; no cambia si está encendido.
    pub(crate) async fn shutdown(&self) {
        if let Some(server) = self.server.lock().await.take() {
            server.shutdown().await;
            log_info!("acceso remoto: cerrado");
        }
    }

    async fn running(&self) -> Option<Server> {
        self.server.lock().await.clone()
    }

    async fn manage(&self, request: RemoteAction) -> Reply<RemoteView> {
        match request {
            RemoteAction::Get => {}
            RemoteAction::Enable { enabled: true } => {
                self.start().await?;
                self.store
                    .update(|saved| saved.enabled = true)
                    .map_err(|_| "storage")?;
            }
            RemoteAction::Enable { enabled: false } => {
                self.store
                    .update(|saved| saved.enabled = false)
                    .map_err(|_| "storage")?;
                self.shutdown().await;
            }
            RemoteAction::Pair => {
                self.running().await.ok_or("disabled")?.offer().await?;
            }
            RemoteAction::Confirm { code, accept } => {
                if !self
                    .running()
                    .await
                    .ok_or("disabled")?
                    .confirm(&code, accept)
                {
                    return Err("expired");
                }
            }
            RemoteAction::CancelPairing => {
                if let Some(server) = self.running().await {
                    server.cancel_pairing();
                }
            }
            RemoteAction::Forget { id } => match self.running().await {
                Some(server) => server.forget(&id).map_err(|_| "storage")?,
                // Con el acceso apagado también se detiene lo que ese aparato dejó corriendo.
                None => {
                    self.store
                        .update(|saved| saved.devices.retain(|device| device.id != id))
                        .map_err(|_| "storage")?;
                    self.host.forgotten(&id);
                }
            },
            RemoteAction::ResetLevel { chat } => {
                self.host
                    .db
                    .set_conversation_approval(&chat, ApprovalLevel::SemiAutomatic)
                    .await
                    .map_err(|_| "not_found")?;
                self.store
                    .update(|saved| saved.levels.retain(|entry| entry.chat != chat))
                    .map_err(|_| "storage")?;
                self.host.changed();
            }
        }
        self.view().await
    }

    async fn view(&self) -> Reply<RemoteView> {
        let server = self.running().await;
        let saved = self.store.read();
        let pairing = match server.as_ref().map(Server::pairing) {
            Some(PairingStatus::Offered {
                payload,
                seconds_left,
            }) => RemotePairingView::Offered {
                qr_svg: qr_svg(&payload)?,
                seconds_left: u32::try_from(seconds_left).unwrap_or(u32::MAX),
            },
            Some(PairingStatus::Confirm { name, code }) => {
                RemotePairingView::Confirm { name, code }
            }
            Some(PairingStatus::Idle) | None => RemotePairingView::Idle,
        };
        let chats = self
            .host
            .db
            .list_conversations()
            .await
            .map_err(|_| "storage")?;
        Ok(RemoteView {
            levels: phone_levels(saved.levels, &chats),
            enabled: saved.enabled,
            running: server.is_some(),
            pairing,
            devices: saved
                .devices
                .into_iter()
                .map(|device| RemoteDeviceView {
                    id: device.id,
                    name: device.name,
                    added_at: u32::try_from(device.added_at).unwrap_or(u32::MAX),
                })
                .collect(),
        })
    }
}

/// Las anotaciones que siguen valiendo: el chat existe y conserva el nivel que puso el teléfono.
fn phone_levels(noted: Vec<PhoneLevel>, chats: &[Conversation]) -> Vec<RemoteLevelView> {
    noted
        .into_iter()
        .filter_map(|entry| {
            let chat = chats.iter().find(|c| c.id == entry.chat)?;
            (chat.approval.as_str() == entry.level).then(|| RemoteLevelView {
                chat: entry.chat,
                title: chat.title.clone(),
                device: entry.device,
                level: chat.approval,
            })
        })
        .collect()
}

fn qr_svg(payload: &str) -> Reply<String> {
    let code = qrcode::QrCode::new(payload).map_err(|_| "unavailable")?;
    Ok(code
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(240, 240)
        .build())
}

/// Enciende o apaga el acceso desde el celular, vincula y olvida aparatos.
///
/// # Errores
/// `denied` fuera del panel; `disabled` si está apagado; `offline` si no hay relay al alcance;
/// `expired` si el código ya no es el que espera; `credentials`, `storage` o `unavailable`.
#[tauri::command]
pub async fn remote_manage(
    window: WebviewWindow,
    service: State<'_, RemoteService>,
    request: RemoteAction,
) -> Reply<RemoteView> {
    if window.label() != PANEL_LABEL {
        return Err("denied");
    }
    service.manage(request).await
}

/// Guarda las imágenes que manda el teléfono, con la misma limpieza que las del panel.
async fn save_images(
    store: Arc<ChatImages>,
    chat: &str,
    images: Vec<String>,
) -> Result<Vec<ImageRef>, String> {
    let decoded = images
        .iter()
        .map(|data| STANDARD.decode(data))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid_input")?;
    let chat = chat.to_owned();
    tokio::task::spawn_blocking(move || store.save(&chat, &decoded))
        .await
        .map_err(|_| "storage")?
        .map_err(|error| match error {
            ImageError::Storage => "storage".to_owned(),
            _ => "invalid_input".to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("boetos-remote-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn it_starts_off_and_remembers_what_was_saved() {
        let file = temporary().join(FILE);
        let store = FileStore::open(file.clone());
        assert!(!store.read().enabled);
        store.update(|saved| saved.enabled = true).unwrap();
        let device = Device {
            id: "a".into(),
            name: "Teléfono".into(),
            added_at: 1,
        };
        store.save(std::slice::from_ref(&device)).unwrap();
        let again = FileStore::open(file.clone()).read();
        assert!(again.enabled, "guardar aparatos no apaga el acceso");
        assert_eq!(again.devices, [device]);
        std::fs::write(&file, b"{roto").unwrap();
        assert!(!FileStore::open(file).read().enabled);
    }

    #[test]
    fn the_key_is_created_once_and_a_broken_one_is_not_replaced() {
        let store = CredentialStore::mock();
        let first = node_key(&store, KEY_REFERENCE).unwrap();
        assert_eq!(node_key(&store, KEY_REFERENCE).unwrap(), first);
        store.set(KEY_REFERENCE, "no-es-una-llave").unwrap();
        assert_eq!(node_key(&store, KEY_REFERENCE), Err("credentials"));
        assert_eq!(key_reference(KEY_REFERENCE, None), KEY_REFERENCE);
        let other = key_reference(KEY_REFERENCE, Some(Path::new("C:/prueba")));
        assert_ne!(other, KEY_REFERENCE);
        assert!(node_key(&store, &other).is_ok());
    }

    #[tokio::test]
    /// Un proyecto borrado, o un nivel inválido, no dejan un chat a medio configurar.
    async fn a_phone_cannot_create_a_chat_with_invalid_configuration() {
        let db = SqliteRepository::open(&temporary().join("t.db"))
            .await
            .unwrap();
        assert_eq!(
            create_chat(&db, "Uno", "automatic", "no-existe").await,
            Err("not_found".into())
        );
        assert_eq!(
            create_chat(&db, "Uno", "total", "").await,
            Err("invalid_input".into())
        );
        assert!(db.list_conversations().await.unwrap().is_empty());

        let project = db
            .create_project("Uno".into(), temporary().to_string_lossy().into_owned(), 1)
            .await
            .unwrap();
        let (chat, changed) = create_chat(&db, " Uno ", "automatic", &project.id)
            .await
            .unwrap();
        assert!(changed);
        assert_eq!(chat.title, "Uno");
        assert_eq!(chat.approval, "automatic");
        assert_eq!(chat.project, project.id);
    }

    #[tokio::test]
    /// Si se perdió `Accepted`, repetir el id devuelve el mensaje original sin agregar otro.
    async fn a_phone_retry_after_a_lost_confirmation_writes_only_one_message() {
        let file = temporary().join("t.db");
        let db = SqliteRepository::open(&file).await.unwrap();
        let chat = db.create_conversation("Uno").await.unwrap();
        let (first, second) = tokio::join!(
            db.append_phone_message(&chat.id, "phone:original".into(), "hola"),
            db.append_phone_message(&chat.id, "phone:original".into(), "hola"),
        );
        let (first, inserted_first) = first.unwrap();
        let (second, inserted_second) = second.unwrap();
        assert_ne!(inserted_first, inserted_second);
        assert_eq!(first.id, second.id);
        let db = SqliteRepository::open(&file).await.unwrap();
        let (replayed, inserted) = db
            .append_phone_message(&chat.id, first.id.clone(), "hola")
            .await
            .unwrap();
        assert!(!inserted);
        assert_eq!(first.id, replayed.id);
        assert!(matches!(
            db.append_phone_message(&chat.id, first.id, "otro mensaje")
                .await,
            Err(RepositoryError::RequestConflict)
        ));
        assert_eq!(db.messages(&chat.id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_phone_sets_level_and_project_of_a_chat() {
        let db = SqliteRepository::open(&temporary().join("t.db"))
            .await
            .unwrap();
        let project = db
            .create_project("Uno".into(), temporary().to_string_lossy().into_owned(), 1)
            .await
            .unwrap();
        let chat = db.create_conversation("uno").await.unwrap();
        let set = configure_chat(
            &db,
            &chat.id,
            Some("automatic".into()),
            Some(project.id.clone()),
        )
        .await
        .unwrap();
        assert_eq!(
            (set.approval.as_str(), set.project.as_str()),
            ("automatic", project.id.as_str())
        );
        let cleared = configure_chat(&db, &chat.id, None, Some(String::new()))
            .await
            .unwrap();
        assert_eq!(
            (cleared.approval.as_str(), cleared.project.as_str()),
            ("automatic", "")
        );
        for (chat, level, project) in [
            ("otro", None, None),
            (chat.id.as_str(), Some("total"), None),
            (chat.id.as_str(), None, Some("no-existe")),
        ] {
            assert!(
                configure_chat(&db, chat, level.map(Into::into), project.map(Into::into))
                    .await
                    .is_err()
            );
        }
    }

    #[test]
    fn forgetting_a_phone_cancels_what_hangs_from_it_and_what_is_still_coming() {
        let phones = Phones::default();
        let running = phones.token("a", CancellationToken::new).child_token();
        let delegated = running.child_token();
        let other = phones.token("b", CancellationToken::new);
        phones.forget("a");
        assert!(running.is_cancelled() && delegated.is_cancelled() && !other.is_cancelled());
        assert!(phones.token("a", CancellationToken::new).is_cancelled());
        phones.pair("a");
        assert!(!phones.token("a", CancellationToken::new).is_cancelled());
    }

    #[test]
    fn a_level_set_by_a_phone_is_listed_until_the_chat_changes() {
        let dir = std::env::temp_dir().join(format!("boetos-levels-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = FileStore::open(dir.join(FILE));
        store
            .save(&[Device {
                id: "a".into(),
                name: "Teléfono".into(),
                added_at: 0,
            }])
            .unwrap();
        note_level(&store, "a", "c1", "automatic");
        store.save(&[]).unwrap();
        let chat = |approval| Conversation {
            id: "c1".into(),
            title: "Informe".into(),
            created_at: String::new(),
            pinned: false,
            approval,
            project_id: None,
        };
        // Se lee del disco: olvidar el aparato o reiniciar no lo borra.
        let noted = FileStore::open(dir.join(FILE)).read().levels;
        let listed = phone_levels(noted.clone(), &[chat(ApprovalLevel::Automatic)]);
        assert_eq!((listed.len(), listed[0].device.as_str()), (1, "Teléfono"));
        assert!(phone_levels(noted, &[chat(ApprovalLevel::Manual)]).is_empty());
        note_level(&store, "a", "c1", "semi_automatic");
        assert!(store.read().levels.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_phone_decides_only_the_cards_it_may() {
        let card = |id: &str, kind: &str, secrets: &str| {
            format!(
                "```boetos-proposal\n{{\"id\":\"{id}\",\"kind\":\"{kind}\",\"secrets\":{secrets},\"buttons\":[\"once\",\"always\",\"reject\"]}}\n```"
            )
        };
        let message = |role, content: String| Message {
            id: "m".into(),
            conversation_id: "c".into(),
            role,
            content,
            ordinal: 1,
            created_at: None,
            status: MessageStatus::Complete,
            reply_to: None,
            error_code: None,
        };
        let cards = [
            card("a", "action", "[]"),
            card("b", "mcp_call", "[]"),
            card("s", "setting", "[]"),
            card("k", "action", "[\"TOKEN\"]"),
        ]
        .join("\n");
        let mut chat = vec![message(MessageRole::Assistant, cards)];
        assert_eq!(phone_card(&chat, "a", "once"), Ok(true));
        for (id, decision) in [("s", "once"), ("k", "once"), ("a", "always")] {
            assert_eq!(phone_card(&chat, id, decision), Err("on_computer".into()));
        }
        assert_eq!(phone_card(&chat, "z", "once"), Err("not_found".into()));
        for id in ["b", "s", "k"] {
            chat.push(message(
                MessageRole::User,
                format!("```boetos-resolution\n{{\"proposal\":\"{id}\"}}\n```"),
            ));
        }
        assert_eq!(phone_card(&chat, "a", "reject"), Ok(false));
        assert_eq!(phone_card(&chat, "b", "once"), Err("expired".into()));
    }

    #[test]
    fn every_builtin_theme_can_travel_to_a_phone() {
        let (themes, warnings) = crate::themes::builtin_themes();
        assert!(warnings.is_empty());
        for theme in themes {
            let drawn = theme.svg.is_some();
            let sent = theme_summary(theme).unwrap();
            assert_eq!(sent.svg.is_some(), drawn, "{}", sent.id);
            for name in ["base", "surface", "ink", "accent", "accent_ink"] {
                assert!(sent.palette.contains_key(name), "{}: {name}", sent.id);
            }
        }
    }

    #[test]
    fn pages_are_cut_by_count_and_size_without_skipping_messages() {
        let message = |n: usize, size: usize| Message {
            id: n.to_string(),
            conversation_id: "c".into(),
            role: MessageRole::User,
            content: "x".repeat(size),
            ordinal: n as u32,
            created_at: None,
            status: MessageStatus::Complete,
            reply_to: None,
            error_code: None,
        };
        // Leídos hacia atrás: quedan los más nuevos, en orden cronológico.
        let older = (0..MAX_MESSAGES + 5).rev().map(|n| message(n, 1)).collect();
        let found = page(older, false, false).unwrap();
        assert_eq!((found.messages.len(), found.more), (MAX_MESSAGES, true));
        assert_eq!(found.messages[0].id, "5");
        assert_eq!(
            found.messages.last().unwrap().id,
            (MAX_MESSAGES + 4).to_string()
        );
        let big = MAX_HISTORY_BYTES / 2 + 1;
        let found = page(vec![message(1, big), message(0, big)], false, false).unwrap();
        assert_eq!(
            (
                found.messages.len(),
                found.more,
                found.messages[0].id.as_str()
            ),
            (1, true, "1")
        );
        // Uno más grande que la página viaja solo; el que no entra en la trama se dice.
        let found = page(vec![message(1, MAX_HISTORY_BYTES * 2)], true, true).unwrap();
        assert_eq!(
            (found.messages.len(), found.more, found.responding),
            (1, false, true)
        );
        assert_eq!(
            page(vec![message(1, MAX_FRAME)], true, false),
            Err("message_too_large".into())
        );
    }
}

//! Acceso desde el celular en la PC (ADR-0018): encenderlo, vincular y olvidar aparatos (solo
//! panel) y atender lo que un celular vinculado puede pedir sobre los chats.
//!
//! La llave privada de la PC vive en el almacén de credenciales del SO. Si está encendido y los
//! aparatos vinculados, en `<datos>/remote.json`.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use boetos_remote::{
    ChatSummary, Device, DeviceStore, Network, PairingStatus, Progress, RemoteHost, RemoteMessage,
    Server,
};
use boetos_tasks::{ApprovalLevel, ConversationRepository, Message, MessageRole, SqliteRepository};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

use crate::{
    chat_ipc::ChatService,
    contract::{
        CONVERSATION_MESSAGE_EVENT, PANEL_LABEL, REMOTE_CHANGED_EVENT, RemoteAction,
        RemoteDeviceView, RemotePairingView, RemoteView,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    orchestrator::Orchestrator,
    shell,
};

type Reply<T> = Result<T, &'static str>;

const KEY_REFERENCE: &str = "remote-node-key";
const FILE: &str = "remote.json";
const TITLE_CHARS: usize = 60;
const MAX_CHATS: usize = 200;
const MAX_MESSAGES: usize = 200;
/// Contenido que entra en una respuesta, holgado respecto de la trama del protocolo.
const MAX_HISTORY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    devices: Vec<Device>,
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
fn key_reference(redirected: Option<&Path>) -> String {
    match redirected {
        None => KEY_REFERENCE.to_owned(),
        Some(dir) => {
            let digest = Sha256::digest(dir.to_string_lossy().as_bytes());
            let suffix: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
            format!("{KEY_REFERENCE}-{suffix}")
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
fn node_key(store: &CredentialStore, reference: &str) -> Reply<[u8; 32]> {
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

/// En «Automático» nadie aprueba nada: un teléfono robado actuaría libre.
fn writable(level: ApprovalLevel) -> bool {
    level != ApprovalLevel::Automatic
}

/// El chat donde escribir: el pedido, si admite mensajes remotos, o uno nuevo que no nace en
/// «Automático».
async fn target_chat(
    db: &dyn ConversationRepository,
    chat: Option<String>,
    text: &str,
) -> Result<String, String> {
    let storage = |_| "storage".to_owned();
    if let Some(chat) = chat {
        let found = db
            .list_conversations()
            .await
            .map_err(storage)?
            .into_iter()
            .find(|c| c.id == chat)
            .ok_or("not_found")?;
        return if writable(found.approval) {
            Ok(found.id)
        } else {
            Err("approval_automatic".into())
        };
    }
    let title: String = text.trim().chars().take(TITLE_CHARS).collect();
    let created = db.create_conversation(&title).await.map_err(storage)?;
    if !writable(created.approval) {
        db.set_conversation_approval(&created.id, ApprovalLevel::SemiAutomatic)
            .await
            .map_err(storage)?;
    }
    Ok(created.id)
}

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
    }
}

/// Los últimos mensajes que entran en una respuesta, en orden, y si quedaron anteriores.
fn page(messages: Vec<Message>) -> (Vec<RemoteMessage>, bool) {
    let total = messages.len();
    let mut bytes = 0;
    let mut kept: Vec<RemoteMessage> = messages
        .into_iter()
        .rev()
        .take(MAX_MESSAGES)
        .take_while(|message| {
            bytes += message.content.len();
            bytes <= MAX_HISTORY_BYTES
        })
        .map(remote_message)
        .collect();
    kept.reverse();
    let earlier = kept.len() < total;
    (kept, earlier)
}

struct Host {
    app: AppHandle,
    db: Arc<SqliteRepository>,
}

#[async_trait]
impl RemoteHost for Host {
    async fn chats(&self) -> Result<Vec<ChatSummary>, String> {
        let chats = self.db.list_conversations().await.map_err(|_| "storage")?;
        Ok(chats
            .into_iter()
            .take(MAX_CHATS)
            .map(|chat| ChatSummary {
                writable: writable(chat.approval),
                id: chat.id,
                title: chat.title,
            })
            .collect())
    }

    async fn messages(&self, chat: &str) -> Result<(Vec<RemoteMessage>, bool), String> {
        let messages = self.db.messages(chat).await.map_err(|_| "not_found")?;
        Ok(page(messages))
    }

    async fn send(
        &self,
        chat: Option<String>,
        text: String,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        let chat = target_chat(self.db.as_ref(), chat, &text).await?;
        let service = self.app.state::<ChatService>();
        let orchestrator = self.app.state::<Orchestrator>();
        // Primero la reserva: en un chat ocupado no se guarda nada.
        let lease = service.claim(&orchestrator, &chat)?;
        let message = self
            .db
            .append_message(&chat, MessageRole::User, &text)
            .await
            .map_err(|_| "storage")?;
        shell::report(
            self.app
                .emit_to(PANEL_LABEL, CONVERSATION_MESSAGE_EVENT, message.clone()),
        );
        // Que el celular ya no esté escuchando no detiene la respuesta.
        let _ = progress.send(Progress::Accepted(remote_message(message)));
        let reply = service
            .answer(&self.app, &orchestrator, lease, &|fragment| {
                if !fragment.text.is_empty() {
                    let _ = progress.send(Progress::Text(fragment.text));
                }
            })
            .await?;
        Ok(remote_message(reply))
    }

    async fn cancel(&self, chat: &str) -> Result<(), String> {
        self.app.state::<ChatService>().cancel(chat);
        Ok(())
    }

    fn changed(&self) {
        shell::report(self.app.emit_to(PANEL_LABEL, REMOTE_CHANGED_EVENT, ()));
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
    let service = RemoteService {
        store: Arc::new(FileStore::open(data.join(FILE))),
        credentials: app.state::<DesktopCredentials>().store(),
        reference: key_reference(redirected),
        host: Arc::new(Host {
            app: app.clone(),
            db,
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
                None => self
                    .store
                    .update(|saved| saved.devices.retain(|device| device.id != id))
                    .map_err(|_| "storage")?,
            },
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
        Ok(RemoteView {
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
        assert_eq!(key_reference(None), KEY_REFERENCE);
        let other = key_reference(Some(Path::new("C:/prueba")));
        assert_ne!(other, KEY_REFERENCE);
        assert!(node_key(&store, &other).is_ok());
    }

    #[tokio::test]
    async fn an_automatic_chat_does_not_take_remote_messages() {
        let db = SqliteRepository::open(&temporary().join("t.db"))
            .await
            .unwrap();
        let chat = db.create_conversation("uno").await.unwrap();
        assert_eq!(
            target_chat(&db, Some(chat.id.clone()), "hola").await,
            Ok(chat.id.clone())
        );
        db.set_conversation_approval(&chat.id, ApprovalLevel::Automatic)
            .await
            .unwrap();
        assert_eq!(
            target_chat(&db, Some(chat.id), "hola").await,
            Err("approval_automatic".into())
        );
        assert_eq!(
            target_chat(&db, Some("otro".into()), "hola").await,
            Err("not_found".into())
        );
        let new = target_chat(&db, None, "  chat nuevo  ").await.unwrap();
        let chats = db.list_conversations().await.unwrap();
        let new = chats.iter().find(|c| c.id == new).unwrap();
        assert_eq!(new.title, "chat nuevo");
        assert!(writable(new.approval));
    }

    #[test]
    fn a_long_history_keeps_the_newest() {
        let message = |n: usize, size: usize| Message {
            id: n.to_string(),
            conversation_id: "c".into(),
            role: MessageRole::User,
            content: "x".repeat(size),
            ordinal: n as u32,
        };
        let (kept, earlier) = page((0..MAX_MESSAGES + 5).map(|n| message(n, 1)).collect());
        assert_eq!((kept.len(), earlier), (MAX_MESSAGES, true));
        assert_eq!(kept.last().unwrap().id, (MAX_MESSAGES + 4).to_string());
        let big = MAX_HISTORY_BYTES / 2 + 1;
        let (kept, earlier) = page(vec![message(0, big), message(1, big)]);
        assert_eq!((kept.len(), earlier, kept[0].id.as_str()), (1, true, "1"));
        let (kept, earlier) = page(vec![message(0, 1)]);
        assert_eq!((kept.len(), earlier), (1, false));
    }
}

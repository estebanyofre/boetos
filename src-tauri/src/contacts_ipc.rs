//! Contactos en la PC (ADR-0040): la llave propia en el almacén del SO, lo conversado en
//! `<datos>/contacts.json` y un único comando para el panel. El protocolo está en
//! `boetos-remote`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use boetos_remote::{Book, BookStore, Contacts, Delivery, Linking, Network};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_notification::NotificationExt as _;
use tokio::sync::Mutex;

use crate::{
    contract::{
        CONTACTS_CHANGED_EVENT, ContactAction, ContactMessageView, ContactView, ContactsView,
        PANEL_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    host_text::english,
};

type Reply<T> = Result<T, &'static str>;

const FILE: &str = "contacts.json";
/// Cada cuánto se reintenta lo que no llegó.
const RETRY: Duration = Duration::from_secs(60);

struct Store {
    file: PathBuf,
    app: Option<AppHandle>,
}

impl BookStore for Store {
    fn save(&self, book: &Book) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(book).map_err(|e| e.to_string())?;
        let temporary = self.file.with_extension("tmp");
        std::fs::write(&temporary, bytes)
            .and_then(|()| std::fs::rename(&temporary, &self.file))
            .map_err(|e| e.to_string())
    }

    fn changed(&self) {
        if let Some(app) = &self.app {
            crate::shell::report(app.emit_to(PANEL_LABEL, CONTACTS_CHANGED_EVENT, ()));
        }
    }

    /// El aviso no lleva el contenido: se lee en el panel.
    fn arrived(&self, from: &str) {
        let Some(app) = &self.app else {
            return;
        };
        if crate::briefing::do_not_disturb() {
            return;
        }
        let body = if english() {
            format!("Message from {from}")
        } else {
            format!("Mensaje de {from}")
        };
        if let Err(error) = app
            .notification()
            .builder()
            .title("Boetos")
            .body(body)
            .show()
        {
            log_warn!("contactos: no se pudo avisar: {error}");
        }
    }
}

pub(crate) struct ContactsService {
    store: Arc<Store>,
    credentials: Arc<CredentialStore>,
    reference: String,
    network: Network,
    running: Mutex<Option<Contacts>>,
}

fn load(file: &Path) -> Book {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            log_warn!("contactos: {FILE} ilegible: {error}");
            Book::default()
        }),
        Err(_) => Book::default(),
    }
}

impl ContactsService {
    pub(crate) fn new(
        dir: &Path,
        credentials: Arc<CredentialStore>,
        reference: String,
        network: Network,
        app: Option<AppHandle>,
    ) -> Self {
        Self {
            store: Arc::new(Store {
                file: dir.join(FILE),
                app,
            }),
            credentials,
            reference,
            network,
            running: Mutex::new(None),
        }
    }

    /// Lo guardado, esté o no encendida la red.
    pub(crate) async fn book(&self) -> Book {
        match self.running.lock().await.as_ref() {
            Some(contacts) => contacts.book(),
            None => load(&self.store.file),
        }
    }

    /// Abre la red si hace falta.
    pub(crate) async fn start(&self) -> Reply<Contacts> {
        let mut running = self.running.lock().await;
        if let Some(contacts) = running.as_ref() {
            return Ok(contacts.clone());
        }
        let (credentials, reference) = (Arc::clone(&self.credentials), self.reference.clone());
        let secret = tauri::async_runtime::spawn_blocking(move || {
            crate::remote_ipc::node_key(&credentials, &reference)
        })
        .await
        .map_err(|_| "unavailable")??;
        let contacts = Contacts::start(
            &secret,
            self.network,
            self.store.clone(),
            load(&self.store.file),
        )
        .await
        .map_err(|error| {
            log_warn!("contactos: {error}");
            "unavailable"
        })?;
        *running = Some(contacts.clone());
        Ok(contacts)
    }

    /// El contacto vinculado que se llama `name`, sin distinguir mayúsculas.
    pub(crate) async fn find(&self, name: &str) -> Option<String> {
        let wanted = name.trim().to_lowercase();
        let book = self.book().await;
        let mut found = book
            .contacts
            .iter()
            .filter(|c| c.linked && c.name.to_lowercase() == wanted);
        // Dos con el mismo nombre: no se adivina.
        let first = found.next()?;
        found.next().is_none().then(|| first.id.clone())
    }

    pub(crate) async fn manage(&self, request: ContactAction) -> Reply<ContactsView> {
        match request {
            ContactAction::Get => {}
            ContactAction::Invite { name } => {
                self.start().await?.invite(&name).await?;
            }
            ContactAction::Join { name, invite } => {
                self.start().await?.join(&name, &invite).await?;
            }
            ContactAction::Confirm { code, accept } => {
                if !self.start().await?.confirm(&code, accept) {
                    return Err("stale");
                }
            }
            ContactAction::Cancel => self.start().await?.cancel(),
            ContactAction::Permit {
                id,
                messages,
                schedule,
            } => self.start().await?.permit(&id, messages, schedule)?,
            ContactAction::Send { id, text, options } => {
                self.start().await?.send(&id, &text, &options)?;
            }
            ContactAction::Reply {
                id,
                request,
                choice,
            } => self.start().await?.reply(&id, &request, choice)?,
            ContactAction::Remove { id, forget } => {
                self.start().await?.remove(&id, forget).await?;
            }
        }
        Ok(self.view().await)
    }

    async fn view(&self) -> ContactsView {
        let linking = self
            .running
            .lock()
            .await
            .as_ref()
            .map_or(Linking::Idle, Contacts::linking);
        let book = self.book().await;
        let (state, payload, peer, code) = match linking {
            Linking::Idle => ("idle", String::new(), String::new(), String::new()),
            Linking::Invited { payload } => ("invited", payload, String::new(), String::new()),
            Linking::Confirm { name, code } => ("confirm", String::new(), name, code),
            Linking::Waiting { code } => ("waiting", String::new(), String::new(), code),
            Linking::Failed => ("failed", String::new(), String::new(), String::new()),
        };
        ContactsView {
            name: book.name,
            state: state.into(),
            invite: payload,
            peer,
            code,
            contacts: book
                .contacts
                .into_iter()
                .map(|c| ContactView {
                    id: c.id,
                    name: c.name,
                    linked: c.linked,
                    can_message: c.can_message,
                    can_schedule: c.can_schedule,
                })
                .collect(),
            messages: book
                .entries
                .into_iter()
                .map(|e| {
                    let (delivery, reason) = match e.delivery {
                        Delivery::Pending => ("pending", String::new()),
                        Delivery::Delivered => ("delivered", String::new()),
                        Delivery::Received => ("received", String::new()),
                        Delivery::Refused(code) => ("refused", code),
                    };
                    ContactMessageView {
                        contact: e.contact,
                        id: e.message.id,
                        outgoing: e.outgoing,
                        at: e.at,
                        text: e.message.text,
                        options: e.message.options,
                        reply_to: e.message.reply_to,
                        choice: e.message.choice,
                        delivery: delivery.into(),
                        reason,
                    }
                })
                .collect(),
        }
    }
}

/// Registra el servicio; la red solo se abre si hay alguien vinculado o la persona lo pide.
pub(crate) fn setup(app: &AppHandle) -> Result<Arc<ContactsService>, Box<dyn std::error::Error>> {
    let data = crate::data_dir::resolve(app)?;
    let redirected = std::env::var_os(crate::data_dir::ENV_VAR)
        .filter(|dir| !dir.is_empty())
        .map(|_| data.as_path());
    let service = Arc::new(ContactsService::new(
        &data,
        app.state::<DesktopCredentials>().store(),
        crate::remote_ipc::key_reference("contact-node-key", redirected),
        Network::Internet,
        Some(app.clone()),
    ));
    app.manage(Arc::clone(&service));
    let background = Arc::clone(&service);
    tauri::async_runtime::spawn(async move {
        loop {
            if background.book().await.contacts.iter().any(|c| c.linked) {
                match background.start().await {
                    Ok(contacts) => contacts.flush().await,
                    Err(code) => log_warn!("contactos: no se pudo encender ({code})"),
                }
            }
            tokio::time::sleep(RETRY).await;
        }
    });
    Ok(service)
}

/// Solo desde el panel: lo hace la persona.
///
/// # Errores
/// `denied` fuera del panel; `invalid`, `offline`, `unlinked`, `too_many`, `stale`, `storage`,
/// `credentials` o `unavailable`.
#[tauri::command]
pub async fn contacts_manage(
    window: WebviewWindow,
    service: State<'_, Arc<ContactsService>>,
    request: ContactAction,
) -> Reply<ContactsView> {
    if window.label() != PANEL_LABEL {
        return Err("denied");
    }
    service.manage(request).await
}

//! App del teléfono: el [`Client`] de `boetos-remote` detrás de comandos, con la llave privada
//! guardada en el almacén de Android (ADR-0018). La parte web nunca ve la llave.

mod places;
mod vault;
mod voice;

use std::{future::Future, sync::Arc, time::Duration};

use boetos_remote::{
    ChatCursor, ChatSummary, Client, ClientError, MessagePage, Network, Offer, Overview, Progress,
    Reminder, RemoteMessage, Route, ThemeSummary, pairing_code,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, ipc::Channel};
use tokio::sync::Mutex;

type Reply<T> = Result<T, String>;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// La PC espera 60 s a que la persona confirme.
const PAIR_TIMEOUT: Duration = Duration::from_secs(75);

/// Lo que se guarda cifrado.
#[derive(Serialize, Deserialize)]
struct Saved {
    secret: [u8; 32],
    qr: String,
}

#[derive(Default)]
struct Session {
    /// Solo con la app desbloqueada y vinculada.
    client: Mutex<Option<Arc<Client>>>,
    /// Vinculación leída del QR, a la espera de la PC.
    pending: Mutex<Option<(Saved, Arc<Client>)>>,
}

impl Session {
    async fn client(&self) -> Reply<Arc<Client>> {
        self.client
            .lock()
            .await
            .clone()
            .ok_or_else(|| "auth".into())
    }
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    Accepted { message: RemoteMessage },
    Text { text: String },
}

fn code(error: ClientError) -> String {
    match error {
        ClientError::Unreachable => "unreachable".into(),
        ClientError::Unlinked => "unlinked".into(),
        ClientError::Refused(code) => code,
    }
}

async fn within<T>(
    limit: Duration,
    request: impl Future<Output = Result<T, ClientError>>,
) -> Reply<T> {
    tokio::time::timeout(limit, request)
        .await
        .map_err(|_| "unreachable".to_owned())?
        .map_err(code)
}

async fn client_for(saved: &Saved) -> Reply<(Offer, Arc<Client>)> {
    let offer = Offer::parse(&saved.qr).map_err(|_| "bad_qr")?;
    let client = Client::new(&saved.secret, Network::Internet, offer.clone())
        .await
        .map_err(code)?;
    Ok((offer, Arc::new(client)))
}

/// Pide huella o PIN y abre lo guardado. Devuelve si el teléfono está vinculado.
#[tauri::command]
async fn unlock(app: AppHandle, session: State<'_, Session>, title: String) -> Reply<bool> {
    vault::authenticate(&app, title).await?;
    let Some(text) = vault::open(&app).await? else {
        return Ok(false);
    };
    let Ok(saved) = serde_json::from_str::<Saved>(&text) else {
        vault::clear(&app).await?;
        return Ok(false);
    };
    let (_, client) = client_for(&saved).await?;
    *session.client.lock().await = Some(client);
    Ok(true)
}

/// Suelta la conexión y la llave de la memoria.
#[tauri::command]
async fn lock(session: State<'_, Session>) -> Reply<()> {
    session.pending.lock().await.take();
    let client = session.client.lock().await.take();
    if let Some(client) = client {
        client.close().await;
    }
    Ok(())
}

/// Lee el QR y devuelve el código de 6 dígitos que la persona compara en la PC.
#[tauri::command]
async fn prepare_pairing(session: State<'_, Session>, qr: String) -> Reply<String> {
    let saved = Saved {
        secret: boetos_remote::new_secret(),
        qr,
    };
    let (offer, client) = client_for(&saved).await?;
    let shown = pairing_code(&offer, &saved.secret);
    *session.pending.lock().await = Some((saved, client));
    Ok(shown)
}

/// Pide la vinculación y, si la PC la confirma, guarda la llave.
#[tauri::command]
async fn confirm_pairing(
    app: AppHandle,
    session: State<'_, Session>,
    name: String,
    title: String,
) -> Reply<()> {
    let (saved, client) = session.pending.lock().await.take().ok_or("bad_qr")?;
    within(PAIR_TIMEOUT, client.pair(&name)).await?;
    let text = serde_json::to_string(&saved).map_err(|_| "storage")?;
    // La PC ya lo aceptó: si la huella o el PIN vencieron mientras tanto, se piden de nuevo.
    if let Err(code) = vault::seal(&app, text.clone()).await {
        if code != "auth" {
            return Err(code);
        }
        vault::authenticate(&app, title).await?;
        vault::seal(&app, text).await?;
    }
    *session.client.lock().await = Some(client);
    Ok(())
}

/// Borra la llave del teléfono. En la PC hay que olvidarlo aparte.
#[tauri::command]
async fn forget(app: AppHandle, session: State<'_, Session>) -> Reply<()> {
    vault::clear(&app).await?;
    lock(session).await
}

#[tauri::command]
/// Lee los chats desde el inicio o tras el cursor exclusivo. El cliente vigila la inactividad.
async fn chats(session: State<'_, Session>, after: Option<ChatCursor>) -> Reply<Overview> {
    session.client().await?.chats(after).await.map_err(code)
}

/// Cancela un recordatorio pendiente o descarta uno perdido en la PC.
#[tauri::command]
async fn remove_reminder(session: State<'_, Session>, id: u32) -> Reply<()> {
    within(REQUEST_TIMEOUT, session.client().await?.remove_reminder(id)).await
}

/// Los recordatorios pendientes y perdidos de la PC.
#[tauri::command]
async fn reminders(session: State<'_, Session>) -> Reply<Vec<Reminder>> {
    within(REQUEST_TIMEOUT, session.client().await?.reminders()).await
}

/// El tema elegido en la PC.
#[tauri::command]
async fn theme(session: State<'_, Session>) -> Reply<ThemeSummary> {
    within(REQUEST_TIMEOUT, session.client().await?.theme()).await
}

#[tauri::command]
/// Lee los últimos mensajes, o una página antes/después de un ordinal exclusivo.
/// No hay plazo total: una lectura que avanza completa la página.
async fn messages(
    session: State<'_, Session>,
    chat: String,
    before: Option<u32>,
    after: Option<u32>,
) -> Reply<MessagePage> {
    session
        .client()
        .await?
        .messages(&chat, before, after)
        .await
        .map_err(code)
}

/// Crea un chat en la PC con su nivel y su proyecto (vacío: ninguno).
#[tauri::command]
async fn create_chat(
    session: State<'_, Session>,
    title: String,
    approval: String,
    project: String,
) -> Reply<ChatSummary> {
    within(
        REQUEST_TIMEOUT,
        session.client().await?.create(&title, &approval, &project),
    )
    .await
}

/// Cambia el nivel o el proyecto de un chat; `None` deja como está.
#[tauri::command]
async fn configure_chat(
    session: State<'_, Session>,
    chat: String,
    approval: Option<String>,
    project: Option<String>,
) -> Reply<ChatSummary> {
    within(
        REQUEST_TIMEOUT,
        session
            .client()
            .await?
            .configure(&chat, approval.as_deref(), project.as_deref()),
    )
    .await
}

/// Por dónde va la conexión con la PC: `direct`, `relay` o nada si todavía no se sabe.
#[tauri::command]
async fn route(session: State<'_, Session>) -> Reply<Option<&'static str>> {
    Ok(session
        .client()
        .await?
        .route()
        .await
        .map(|route| match route {
            Route::Direct => "direct",
            Route::Relay => "relay",
        }))
}

fn forwarded(event: Progress) -> Event {
    match event {
        Progress::Accepted(message) => Event::Accepted { message },
        Progress::Text(text) => Event::Text { text },
    }
}

/// Envía texto con el UUID del intento (el mismo al reintentar) y transmite su progreso.
/// Devuelve la respuesta o el mensaje ya guardado si fue un reintento. Sin plazo total;
/// si falla la conexión o la PC rechaza el envío, devuelve el código para la pantalla.
#[tauri::command]
async fn send(
    session: State<'_, Session>,
    chat: String,
    text: String,
    request_id: String,
    images: Vec<String>,
    progress: Channel<Event>,
) -> Reply<RemoteMessage> {
    let client = session.client().await?;
    client
        .send(&chat, &text, &request_id, images, |event| {
            let _ = progress.send(forwarded(event));
        })
        .await
        .map_err(code)
}

/// Decide una tarjeta del chat (`once` o `reject`) y sigue como `send`.
#[tauri::command]
async fn resolve(
    session: State<'_, Session>,
    chat: String,
    card: String,
    decision: String,
    progress: Channel<Event>,
) -> Reply<RemoteMessage> {
    let client = session.client().await?;
    client
        .resolve(&chat, &card, &decision, |event| {
            let _ = progress.send(forwarded(event));
        })
        .await
        .map_err(code)
}

#[tauri::command]
async fn cancel(session: State<'_, Session>, chat: String) -> Reply<()> {
    within(REQUEST_TIMEOUT, session.client().await?.cancel(&chat)).await
}

#[tauri::command]
async fn goal(
    session: State<'_, Session>,
    chat: String,
    action: Option<String>,
) -> Reply<Option<boetos_remote::GoalSummary>> {
    within(
        REQUEST_TIMEOUT,
        session.client().await?.goal(&chat, action.as_deref()),
    )
    .await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(Session::default())
        .plugin(vault::init())
        .plugin(places::init())
        .plugin(voice::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            unlock,
            lock,
            prepare_pairing,
            confirm_pairing,
            forget,
            chats,
            theme,
            reminders,
            remove_reminder,
            messages,
            create_chat,
            configure_chat,
            send,
            resolve,
            cancel,
            goal,
            route,
            places::places_read,
            places::places_locate,
            places::places_sync,
            places::places_clear,
            voice::listen,
            voice::stop_listening,
            voice::speak,
            voice::stop_speaking
        ]);
    // El DNS de iroh lee la configuración del sistema por `ndk-context`, que Tauri ya inicializa:
    // hacerlo de nuevo aborta el proceso.
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    #[allow(clippy::expect_used)]
    builder
        .run(tauri::generate_context!())
        .expect("no se pudo iniciar la app");
}

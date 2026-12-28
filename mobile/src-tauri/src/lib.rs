//! App del teléfono: el [`Client`] de `boetos-remote` detrás de comandos, con la llave privada
//! guardada en el almacén de Android (ADR-0018). La parte web nunca ve la llave.

mod vault;

use std::{future::Future, sync::Arc, time::Duration};

use boetos_remote::{
    ChatSummary, Client, ClientError, Network, Offer, Progress, RemoteMessage, pairing_code,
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
) -> Reply<()> {
    let (saved, client) = session.pending.lock().await.take().ok_or("bad_qr")?;
    within(PAIR_TIMEOUT, client.pair(&name)).await?;
    let text = serde_json::to_string(&saved).map_err(|_| "storage")?;
    vault::seal(&app, text).await?;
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
async fn chats(session: State<'_, Session>) -> Reply<Vec<ChatSummary>> {
    within(REQUEST_TIMEOUT, session.client().await?.chats()).await
}

#[tauri::command]
async fn messages(
    session: State<'_, Session>,
    chat: String,
) -> Reply<(Vec<RemoteMessage>, bool)> {
    within(REQUEST_TIMEOUT, session.client().await?.messages(&chat)).await
}

/// Sin plazo total: una respuesta puede tardar minutos y la conexión detecta sola su corte.
#[tauri::command]
async fn send(
    session: State<'_, Session>,
    chat: Option<String>,
    text: String,
    progress: Channel<Event>,
) -> Reply<RemoteMessage> {
    let client = session.client().await?;
    client
        .send(chat.as_deref(), &text, |event| {
            let _ = progress.send(match event {
                Progress::Accepted(message) => Event::Accepted { message },
                Progress::Text(text) => Event::Text { text },
            });
        })
        .await
        .map_err(code)
}

#[tauri::command]
async fn cancel(session: State<'_, Session>, chat: String) -> Reply<()> {
    within(REQUEST_TIMEOUT, session.client().await?.cancel(&chat)).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(Session::default())
        .plugin(vault::init())
        .invoke_handler(tauri::generate_handler![
            unlock,
            lock,
            prepare_pairing,
            confirm_pairing,
            forget,
            chats,
            messages,
            send,
            cancel
        ]);
    #[cfg(target_os = "android")]
    let builder = builder
        .plugin(tauri_plugin_barcode_scanner::init())
        .setup(|app| {
            android_context(app)?;
            Ok(())
        });
    #[allow(clippy::expect_used)]
    builder
        .run(tauri::generate_context!())
        .expect("no se pudo iniciar la app");
}

/// El DNS de iroh lee los servidores del sistema por JNI: necesita la máquina virtual y el
/// contexto de la aplicación antes de abrir la red.
#[cfg(target_os = "android")]
fn android_context(app: &tauri::App) -> tauri::Result<()> {
    use tauri::Manager;

    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    window.with_webview(|webview| {
        webview.jni_handle().exec(|env, activity, _| {
            let context = env
                .call_method(
                    activity,
                    "getApplicationContext",
                    "()Landroid/content/Context;",
                    &[],
                )
                .and_then(|value| value.l())
                .and_then(|context| env.new_global_ref(context));
            let (Ok(context), Ok(vm)) = (context, env.get_java_vm()) else {
                return;
            };
            // SAFETY: la máquina virtual vive lo que el proceso y la referencia global se
            // filtra a propósito, así que los dos punteros valen hasta la salida.
            unsafe {
                iroh::dns::install_android_jni_context(
                    vm.get_java_vm_pointer().cast(),
                    context.as_obj().as_raw().cast(),
                );
            }
            std::mem::forget(context);
        });
    })
}

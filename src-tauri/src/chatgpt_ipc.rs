//! Sesión de ChatGPT (Sign in with ChatGPT): usar el plan de la cuenta en lugar de una clave.
//!
//! La cuenta registrada y sus tokens viven solo en el almacén de credenciales del sistema; la UI
//! recibe un resumen sin secretos. El agente no tiene ninguna acción para iniciar ni cerrar la
//! sesión: son comandos del panel.
//!
//! Los tokens superan el tope por credencial de Windows (2560 bytes), así que el registro se
//! guarda en partes. Una cabecera dice qué generación de partes vale: se escriben las nuevas,
//! después la cabecera y recién entonces se borran las viejas, de modo que una escritura fallida
//! deja la sesión anterior entera.

use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use boetos_provider::{
    CancellationToken,
    oauth::{self, Endpoints, Identity, OAuthError, Registration, Tokens},
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use zeroize::Zeroizing;

use crate::{
    contract::{ChatGptView, PANEL_LABEL},
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    desktop_open,
};

/// Cabecera `v1:<generación>:<partes>` del registro en partes.
const HEAD: &str = "chatgpt-session";
/// Identificador de la instalación; sobrevive al cierre de sesión.
const HOST: &str = "chatgpt-host";
/// Entrada del inicio de sesión OAuth manual de versiones anteriores, que se borra.
const LEGACY: &str = "chat-oauth";
/// Bytes por parte, con margen bajo el tope de Windows.
const PART_BYTES: usize = 2000;
const MAX_PARTS: usize = 16;

type Reply<T> = Result<T, &'static str>;

/// Cuenta registrada; `tokens` es `None` tras cerrar sesión.
#[derive(Clone, Serialize, Deserialize)]
struct Account {
    client_id: String,
    identity: Identity,
    tokens: Option<Tokens>,
    /// La persona ya vio el aviso de que se usa su plan.
    welcomed: bool,
}

/// Estado de la sesión, compartido con el chat.
pub struct ChatGpt {
    credentials: Arc<CredentialStore>,
    endpoints: Endpoints,
    /// `None` = todavía no se leyó. El candado también serializa las renovaciones: el token de
    /// renovación rota y no se puede usar dos veces.
    account: tokio::sync::Mutex<Option<Option<Account>>>,
    login: Mutex<Option<CancellationToken>>,
}

/// Registra el servicio; debe ir después de las credenciales y antes del chat.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let credentials = app.state::<DesktopCredentials>().store();
    drop_legacy(&credentials);
    app.manage(Arc::new(ChatGpt::new(credentials, Endpoints::openai())));
    Ok(())
}

/// Borra la sesión del inicio de sesión OAuth manual, que ya no se usa.
fn drop_legacy(credentials: &CredentialStore) {
    if credentials.delete(LEGACY).is_err() {
        log_warn!("chatgpt: no se pudo borrar la sesión OAuth anterior");
    }
}

impl ChatGpt {
    pub(crate) fn new(credentials: Arc<CredentialStore>, endpoints: Endpoints) -> Self {
        Self {
            credentials,
            endpoints,
            account: tokio::sync::Mutex::new(None),
            login: Mutex::default(),
        }
    }

    /// Lee la cuenta la primera vez. Un fallo del almacén no se guarda como «sin cuenta».
    async fn load<'a>(
        &self,
        cache: &'a mut Option<Option<Account>>,
    ) -> Reply<&'a mut Option<Account>> {
        if cache.is_none() {
            let store = Arc::clone(&self.credentials);
            let account = tauri::async_runtime::spawn_blocking(move || read_parts(&store))
                .await
                .map_err(|_| "unavailable")??;
            *cache = Some(account.and_then(|text| serde_json::from_str(&text).ok()));
        }
        cache.as_mut().ok_or("unavailable")
    }

    async fn save(&self, account: &Account) -> Reply<()> {
        let store = Arc::clone(&self.credentials);
        let json = Zeroizing::new(serde_json::to_string(account).map_err(|_| "unavailable")?);
        tauri::async_runtime::spawn_blocking(move || write_parts(&store, &json))
            .await
            .map_err(|_| "unavailable")?
    }

    async fn view(&self) -> Reply<ChatGptView> {
        let mut cache = self.account.lock().await;
        Ok(view(self.load(&mut cache).await?.as_ref()))
    }

    /// Token de acceso vigente para pedirle algo a OpenAI; renueva si está por vencer.
    ///
    /// # Errores
    /// `chatgpt_signed_out` (no hay sesión o terminó), `chatgpt_plan_disabled` (no se permitió
    /// usar el plan), `chatgpt_unavailable` (venció y no se pudo renovar ahora) y `unavailable`
    /// (almacén de credenciales).
    pub(crate) async fn access_token(&self) -> Reply<Zeroizing<String>> {
        let mut cache = self.account.lock().await;
        let account = self
            .load(&mut cache)
            .await?
            .as_mut()
            .ok_or("chatgpt_signed_out")?;
        let tokens = account.tokens.as_ref().ok_or("chatgpt_signed_out")?;
        if !tokens.plan_granted() {
            return Err("chatgpt_plan_disabled");
        }
        if tokens.is_stale(oauth::now_secs()) {
            match oauth::refresh(&self.endpoints, &account.client_id, tokens).await {
                Ok(fresh) => {
                    account.tokens = Some(fresh);
                    // Si no se puede guardar, la memoria conserva el token rotado.
                    if self.save(account).await.is_err() {
                        log_warn!("chatgpt: no se pudo guardar la sesión renovada");
                    }
                }
                Err(OAuthError::SessionEnded) => {
                    account.tokens = None;
                    if self.save(account).await.is_err() {
                        log_warn!("chatgpt: no se pudo borrar la sesión terminada");
                    }
                    return Err("chatgpt_signed_out");
                }
                // Fallo pasajero: el token sirve mientras no haya vencido del todo.
                Err(_) if tokens.expires_at > oauth::now_secs() => {}
                Err(_) => return Err("chatgpt_unavailable"),
            }
        }
        let tokens = account.tokens.as_ref().ok_or("chatgpt_signed_out")?;
        Ok(Zeroizing::new(tokens.access_token.clone()))
    }

    /// OpenAI rechazó el token (por ejemplo, se desconectó la app en ChatGPT): se intenta
    /// renovar ya, y si la sesión terminó quedan borrados los tokens.
    pub(crate) async fn rejected(&self) {
        {
            let mut cache = self.account.lock().await;
            let Ok(Some(account)) = self.load(&mut cache).await else {
                return;
            };
            let Some(tokens) = account.tokens.as_mut() else {
                return;
            };
            tokens.expires_at = 0;
        }
        // El resultado no importa: el pedido original ya falló.
        let _ = self.access_token().await;
    }

    async fn host_id(&self) -> Reply<String> {
        let store = Arc::clone(&self.credentials);
        tauri::async_runtime::spawn_blocking(move || {
            if let Some(known) = store.get(HOST).map_err(|_| "unavailable")? {
                return Ok(known.expose().to_owned());
            }
            let id = oauth::new_host_id();
            store.set(HOST, &id).map_err(|_| "unavailable")?;
            Ok(id)
        })
        .await
        .map_err(|_| "unavailable")?
    }

    /// Inicia sesión en el navegador. `another` registra una cuenta nueva en lugar de volver a la
    /// guardada. Un intento fallido no toca lo que había.
    async fn sign_in(
        &self,
        another: bool,
        open: impl FnOnce(&str) -> bool + Send,
    ) -> Reply<ChatGptView> {
        let cancel = CancellationToken::new();
        {
            let mut active = self.login.lock().map_err(|_| "unavailable")?;
            if active.is_some() {
                return Err("busy");
            }
            *active = Some(cancel.clone());
        }
        let result = self.run_sign_in(another, open, &cancel).await;
        if let Ok(mut active) = self.login.lock() {
            active.take();
        }
        result
    }

    async fn run_sign_in(
        &self,
        another: bool,
        open: impl FnOnce(&str) -> bool + Send,
        cancel: &CancellationToken,
    ) -> Reply<ChatGptView> {
        let registration = {
            let mut cache = self.account.lock().await;
            self.load(&mut cache)
                .await?
                .as_ref()
                .filter(|_| !another)
                .map(|account| Registration {
                    client_id: account.client_id.clone(),
                    subject: account.identity.subject.clone(),
                    email: account.identity.email.clone(),
                    id_token_hint: account.tokens.as_ref().map(|t| t.id_token.clone()),
                    ask_consent: account.tokens.as_ref().is_some_and(|t| !t.plan_granted()),
                })
        };
        let host = self.host_id().await?;
        let (listener, port) = oauth::bind_loopback().await.map_err(code)?;
        let attempt = oauth::begin(&self.endpoints, &host, registration, port).map_err(code)?;
        if !open(attempt.url.as_str()) {
            return Err("browser");
        }
        let callback = oauth::wait_for_callback(
            &listener,
            &self.endpoints,
            &attempt,
            oauth::LOGIN_TIMEOUT,
            cancel,
        )
        .await
        .map_err(code)?;
        let session = oauth::complete(&self.endpoints, &attempt, callback)
            .await
            .map_err(code)?;
        if cancel.is_cancelled() {
            return Err("cancelled");
        }
        let mut cache = self.account.lock().await;
        let slot = self.load(&mut cache).await?;
        let welcomed = slot
            .as_ref()
            .is_some_and(|old| old.client_id == session.client_id && old.welcomed);
        let account = Account {
            client_id: session.client_id,
            identity: session.identity,
            tokens: Some(session.tokens),
            welcomed,
        };
        self.save(&account).await?;
        *slot = Some(account);
        Ok(view(slot.as_ref()))
    }

    fn cancel(&self) {
        if let Ok(active) = self.login.lock()
            && let Some(token) = active.as_ref()
        {
            token.cancel();
        }
    }

    /// Revoca la sesión en OpenAI y borra los tokens; conserva la cuenta registrada.
    async fn sign_out(&self) -> Reply<ChatGptView> {
        self.cancel();
        let mut cache = self.account.lock().await;
        let slot = self.load(&mut cache).await?;
        let mut unconfirmed = false;
        if let Some(account) = slot.as_mut()
            && let Some(tokens) = account.tokens.take()
        {
            unconfirmed = match tokens.refresh_token.as_deref() {
                Some(refresh) => !oauth::revoke(&self.endpoints, &account.client_id, refresh).await,
                None => true,
            };
            self.save(account).await?;
        }
        Ok(ChatGptView {
            revocation_unconfirmed: unconfirmed,
            ..view(slot.as_ref())
        })
    }

    async fn acknowledge(&self) -> Reply<ChatGptView> {
        let mut cache = self.account.lock().await;
        let slot = self.load(&mut cache).await?;
        if let Some(account) = slot.as_mut() {
            account.welcomed = true;
            self.save(account).await?;
        }
        Ok(view(slot.as_ref()))
    }
}

fn view(account: Option<&Account>) -> ChatGptView {
    let tokens = account.and_then(|a| a.tokens.as_ref());
    let plan_enabled = tokens.is_some_and(Tokens::plan_granted);
    ChatGptView {
        connected: tokens.is_some(),
        plan_enabled,
        registered: account.is_some(),
        email: account.and_then(|a| a.identity.email.clone()),
        show_welcome: plan_enabled && account.is_some_and(|a| !a.welcomed),
        revocation_unconfirmed: false,
    }
}

/// Traduce un error de inicio de sesión a un código estable para la UI.
fn code(error: OAuthError) -> &'static str {
    match error {
        OAuthError::Denied => "denied_login",
        OAuthError::StateMismatch => "state_mismatch",
        OAuthError::Exchange => "exchange",
        OAuthError::InvalidIdToken => "id_token",
        OAuthError::OtherAccount => "other_account",
        OAuthError::SessionEnded => "chatgpt_signed_out",
        OAuthError::Cancelled => "cancelled",
    }
}

fn head(store: &CredentialStore) -> Reply<Option<(char, usize)>> {
    let Some(value) = store.get(HEAD).map_err(|_| "unavailable")? else {
        return Ok(None);
    };
    let mut fields = value.expose().split(':');
    Ok(match (fields.next(), fields.next(), fields.next()) {
        (Some("v1"), Some(generation @ ("a" | "b")), Some(count)) => count
            .parse()
            .ok()
            .filter(|n| (1..=MAX_PARTS).contains(n))
            .map(|n| (if generation == "a" { 'a' } else { 'b' }, n)),
        _ => None,
    })
}

fn part(generation: char, index: usize) -> String {
    format!("{HEAD}-{generation}-{index}")
}

fn read_parts(store: &CredentialStore) -> Reply<Option<Zeroizing<String>>> {
    let Some((generation, count)) = head(store)? else {
        return Ok(None);
    };
    let mut encoded = Zeroizing::new(String::new());
    for index in 0..count {
        match store
            .get(&part(generation, index))
            .map_err(|_| "unavailable")?
        {
            Some(secret) => encoded.push_str(secret.expose()),
            None => return Ok(None),
        }
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded.as_bytes()).ok();
    Ok(bytes
        .and_then(|b| String::from_utf8(b).ok())
        .map(Zeroizing::new))
}

fn write_parts(store: &CredentialStore, json: &str) -> Reply<()> {
    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(json));
    let parts: Vec<&str> = encoded
        .as_bytes()
        .chunks(PART_BYTES)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
        .collect();
    if parts.len() > MAX_PARTS {
        return Err("unavailable");
    }
    let previous = head(store)?;
    let generation = match previous {
        Some(('a', _)) => 'b',
        _ => 'a',
    };
    for (index, text) in parts.iter().enumerate() {
        store
            .set(&part(generation, index), text)
            .map_err(|_| "unavailable")?;
    }
    store
        .set(HEAD, &format!("v1:{generation}:{}", parts.len()))
        .map_err(|_| "unavailable")?;
    if let Some((old, count)) = previous {
        for index in 0..count {
            // Una parte vieja que no se pueda borrar ya no se lee.
            let _ = store.delete(&part(old, index));
        }
    }
    Ok(())
}

fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Resumen de la sesión (sin secretos).
#[tauri::command]
pub async fn chatgpt_get(
    window: WebviewWindow,
    service: State<'_, Arc<ChatGpt>>,
) -> Reply<ChatGptView> {
    panel(window.label())?;
    service.view().await
}

/// Abre el navegador y espera el inicio de sesión (hasta 3 minutos). `another` usa otra cuenta.
#[tauri::command]
pub async fn chatgpt_login(
    window: WebviewWindow,
    service: State<'_, Arc<ChatGpt>>,
    another: bool,
) -> Reply<ChatGptView> {
    panel(window.label())?;
    service
        .sign_in(another, |url| desktop_open::url(url).is_ok())
        .await
}

/// Cancela el inicio de sesión que espera el navegador.
#[tauri::command]
pub fn chatgpt_cancel(window: WebviewWindow, service: State<'_, Arc<ChatGpt>>) -> Reply<()> {
    panel(window.label())?;
    service.cancel();
    Ok(())
}

/// Cierra la sesión: la revoca y borra los tokens.
#[tauri::command]
pub async fn chatgpt_logout(
    window: WebviewWindow,
    service: State<'_, Arc<ChatGpt>>,
) -> Reply<ChatGptView> {
    panel(window.label())?;
    service.sign_out().await
}

/// La persona vio el aviso de que se usa su plan.
#[tauri::command]
pub async fn chatgpt_ack(
    window: WebviewWindow,
    service: State<'_, Arc<ChatGpt>>,
) -> Reply<ChatGptView> {
    panel(window.label())?;
    service.acknowledge().await
}

/// Abre en el navegador la página de consumo de ChatGPT (dirección fija).
#[tauri::command]
pub fn chatgpt_open_usage(window: WebviewWindow) -> Reply<()> {
    panel(window.label())?;
    desktop_open::url(oauth::USAGE_URL).map_err(|_| "browser")
}

#[cfg(test)]
pub(crate) mod tests;

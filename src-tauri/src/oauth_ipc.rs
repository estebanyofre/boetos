//! Inicio de sesión OAuth (PKCE) para usar un modelo con la cuenta de una plataforma (solo panel).
//!
//! La configuración de la app registrada (cliente, URLs, permisos) y los tokens viven juntos,
//! como un único JSON, en el almacén de credenciales del sistema bajo [`OAUTH_REFERENCE`]; la
//! UI solo recibe un resumen sin secretos. Mientras hay una sesión iniciada, el chat usa el
//! token de acceso (renovándolo si vence) en lugar de la clave guardada.

use std::sync::{Arc, Mutex};

use boetos_provider::{
    CancellationToken, OAUTH_PREFIX,
    oauth::{self, OAuthConfig, OAuthError, Tokens},
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use zeroize::Zeroizing;

use crate::{
    contract::{OAuthInput, OAuthView, PANEL_LABEL},
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
};

/// Referencia fija del JSON de OAuth en el almacén del sistema.
const OAUTH_REFERENCE: &str = "chat-oauth";

type Reply<T> = Result<T, &'static str>;

/// Lo que se guarda: la configuración y, tras iniciar sesión, los tokens.
#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    config: OAuthConfig,
    tokens: Option<Tokens>,
}

/// Estado del módulo: el almacén de claves y el inicio de sesión en curso.
pub struct OAuthService {
    credentials: Arc<CredentialStore>,
    active: Mutex<Option<CancellationToken>>,
}

/// Registra el servicio; debe ir después de las credenciales.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(OAuthService {
        credentials: app.state::<DesktopCredentials>().store(),
        active: Mutex::default(),
    });
    Ok(())
}

fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Traduce un error de OAuth a un código estable para la UI.
fn code(error: OAuthError) -> &'static str {
    match error {
        OAuthError::InvalidConfiguration => "invalid_config",
        OAuthError::Denied => "denied_login",
        OAuthError::StateMismatch => "state_mismatch",
        OAuthError::Exchange => "exchange",
        OAuthError::Cancelled => "cancelled",
    }
}

/// Lee lo guardado fuera de los hilos async; `None` si no hay o no se entiende.
async fn read(store: &Arc<CredentialStore>) -> Reply<Option<Stored>> {
    let store = Arc::clone(store);
    let raw = tauri::async_runtime::spawn_blocking(move || {
        store
            .get(OAUTH_REFERENCE)
            .map(|s| s.map(|s| Zeroizing::new(s.expose().to_owned())))
    })
    .await
    .map_err(|_| "unavailable")?
    .map_err(|_| "unavailable")?;
    Ok(raw.and_then(|text| serde_json::from_str(&text).ok()))
}

async fn write(store: &Arc<CredentialStore>, stored: &Stored) -> Reply<()> {
    let store = Arc::clone(store);
    let json = Zeroizing::new(serde_json::to_string(stored).map_err(|_| "unavailable")?);
    tauri::async_runtime::spawn_blocking(move || store.set(OAUTH_REFERENCE, &json))
        .await
        .map_err(|_| "unavailable")?
        .map_err(|_| "invalid_config")
}

fn view(stored: Option<&Stored>) -> OAuthView {
    match stored {
        Some(s) => OAuthView {
            configured: true,
            connected: s.tokens.is_some(),
            client_id: s.config.client_id.clone(),
            has_client_secret: s
                .config
                .client_secret
                .as_ref()
                .is_some_and(|c| !c.is_empty()),
            auth_url: s.config.auth_url.clone(),
            token_url: s.config.token_url.clone(),
            scopes: s.config.scopes.clone(),
            expires_at: s.tokens.as_ref().map(|t| t.expires_at),
        },
        None => OAuthView {
            configured: false,
            connected: false,
            client_id: String::new(),
            has_client_secret: false,
            auth_url: String::new(),
            token_url: String::new(),
            scopes: Vec::new(),
            expires_at: None,
        },
    }
}

/// Token de acceso vigente con el prefijo de OAuth, listo para usarse como credencial del
/// proveedor. Renueva el token si está por vencer; `None` si no hay sesión iniciada o no se
/// pudo renovar (el chat cae entonces a la clave guardada, si la hay).
pub(crate) async fn access_secret(store: &Arc<CredentialStore>) -> Option<Zeroizing<String>> {
    let mut stored = read(store).await.ok()??;
    let mut tokens = stored.tokens.clone()?;
    if tokens.is_stale(oauth::now_secs()) {
        tokens = oauth::refresh(&stored.config, &tokens).await.ok()?;
        stored.tokens = Some(tokens.clone());
        write(store, &stored).await.ok()?;
    }
    Some(Zeroizing::new(format!(
        "{OAUTH_PREFIX}{}",
        tokens.access_token
    )))
}

/// Abre `url` en el navegador predeterminado, sin pasar por un intérprete de comandos.
fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    command.spawn().is_ok()
}

impl OAuthService {
    async fn state(&self) -> Reply<OAuthView> {
        Ok(view(read(&self.credentials).await?.as_ref()))
    }

    /// Guarda la configuración conservando los tokens y el secreto del cliente si no cambian;
    /// si cambia el cliente o las URLs, la sesión anterior ya no sirve y se descarta.
    async fn save(&self, input: OAuthInput) -> Reply<OAuthView> {
        let previous = read(&self.credentials).await?;
        let secret = input.client_secret.filter(|s| !s.is_empty()).or_else(|| {
            previous
                .as_ref()
                .and_then(|p| p.config.client_secret.clone())
        });
        let config = OAuthConfig {
            client_id: input.client_id.trim().to_owned(),
            client_secret: secret,
            auth_url: input.auth_url.trim().to_owned(),
            token_url: input.token_url.trim().to_owned(),
            scopes: input
                .scopes
                .into_iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
        };
        if !config.is_valid() {
            return Err("invalid_config");
        }
        let tokens = previous
            .filter(|p| p.config == config)
            .and_then(|p| p.tokens);
        let stored = Stored { config, tokens };
        write(&self.credentials, &stored).await?;
        Ok(view(Some(&stored)))
    }

    /// Inicia sesión en el navegador y espera la vuelta; guarda los tokens.
    async fn login(&self) -> Reply<OAuthView> {
        let mut stored = read(&self.credentials).await?.ok_or("app_missing")?;
        let cancel = CancellationToken::new();
        {
            let mut active = self.active.lock().map_err(|_| "unavailable")?;
            if active.is_some() {
                return Err("busy");
            }
            *active = Some(cancel.clone());
        }
        let result = self.run_login(&mut stored, &cancel).await;
        if let Ok(mut active) = self.active.lock() {
            active.take();
        }
        result?;
        write(&self.credentials, &stored).await?;
        Ok(view(Some(&stored)))
    }

    async fn run_login(&self, stored: &mut Stored, cancel: &CancellationToken) -> Reply<()> {
        let (listener, port) = oauth::bind_loopback().await.map_err(code)?;
        let redirect = oauth::redirect_uri(port);
        let (verifier, challenge) = oauth::pkce();
        let state = oauth::new_state();
        let url =
            oauth::authorize_url(&stored.config, &redirect, &challenge, &state).map_err(code)?;
        if !open_browser(url.as_str()) {
            return Err("browser");
        }
        let auth = oauth::wait_for_code(&listener, &state, oauth::LOGIN_TIMEOUT, cancel)
            .await
            .map_err(code)?;
        stored.tokens = Some(
            oauth::exchange_code(&stored.config, &auth, &verifier, &redirect)
                .await
                .map_err(code)?,
        );
        Ok(())
    }

    /// Cierra la sesión: borra los tokens y deja la configuración.
    async fn logout(&self) -> Reply<OAuthView> {
        let mut stored = read(&self.credentials).await?;
        if let Some(s) = stored.as_mut() {
            s.tokens = None;
            write(&self.credentials, s).await?;
        }
        Ok(view(stored.as_ref()))
    }
}

/// Resumen del inicio de sesión (sin secretos).
#[tauri::command]
pub async fn oauth_get(
    window: WebviewWindow,
    service: State<'_, OAuthService>,
) -> Reply<OAuthView> {
    panel(window.label())?;
    service.state().await
}

/// Guarda la app registrada (cliente, URLs, permisos); `client_secret` vacío conserva el previo.
#[tauri::command]
pub async fn oauth_save(
    window: WebviewWindow,
    service: State<'_, OAuthService>,
    input: OAuthInput,
) -> Reply<OAuthView> {
    panel(window.label())?;
    service.save(input).await
}

/// Abre el navegador, espera el inicio de sesión (hasta 3 minutos) y guarda los tokens.
#[tauri::command]
pub async fn oauth_login(
    window: WebviewWindow,
    service: State<'_, OAuthService>,
) -> Reply<OAuthView> {
    panel(window.label())?;
    service.login().await
}

/// Cancela el inicio de sesión que espera el navegador.
#[tauri::command]
pub fn oauth_cancel(window: WebviewWindow, service: State<'_, OAuthService>) -> Reply<()> {
    panel(window.label())?;
    if let Ok(active) = service.active.lock()
        && let Some(token) = active.as_ref()
    {
        token.cancel();
    }
    Ok(())
}

/// Cierra la sesión (borra los tokens).
#[tauri::command]
pub async fn oauth_logout(
    window: WebviewWindow,
    service: State<'_, OAuthService>,
) -> Reply<OAuthView> {
    panel(window.label())?;
    service.logout().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> OAuthService {
        OAuthService {
            credentials: Arc::new(CredentialStore::mock()),
            active: Mutex::default(),
        }
    }

    fn input(client: &str) -> OAuthInput {
        OAuthInput {
            client_id: client.into(),
            client_secret: Some("secreto".into()),
            auth_url: "https://cuenta.example.com/auth".into(),
            token_url: "https://cuenta.example.com/token".into(),
            scopes: vec!["modelos".into(), " ".into()],
        }
    }

    #[tokio::test]
    async fn the_view_never_carries_secrets_and_keeps_the_secret_on_resave() {
        let service = service();
        assert!(!service.state().await.unwrap().configured);
        let saved = service.save(input("cliente")).await.unwrap();
        assert!(saved.configured && !saved.connected && saved.has_client_secret);
        assert_eq!(saved.scopes, ["modelos"]);
        // Sin secreto nuevo se conserva el anterior.
        let mut again = input("cliente");
        again.client_secret = None;
        assert!(service.save(again).await.unwrap().has_client_secret);
        assert_eq!(
            service
                .save(OAuthInput {
                    auth_url: "http://x.example/a".into(),
                    ..input("c")
                })
                .await
                .unwrap_err(),
            "invalid_config"
        );
    }

    #[tokio::test]
    async fn a_session_survives_resaving_the_same_config_but_not_changing_it() {
        let service = service();
        service.save(input("cliente")).await.unwrap();
        let mut stored = read(&service.credentials).await.unwrap().unwrap();
        stored.tokens = Some(Tokens {
            access_token: "acc".into(),
            refresh_token: None,
            expires_at: oauth::now_secs() + 3600,
        });
        write(&service.credentials, &stored).await.unwrap();
        assert!(service.save(input("cliente")).await.unwrap().connected);
        let secret = access_secret(&service.credentials).await.unwrap();
        assert_eq!(secret.as_str(), "oauth:acc");
        assert!(!service.save(input("otro")).await.unwrap().connected);
        assert!(access_secret(&service.credentials).await.is_none());
    }

    #[tokio::test]
    async fn logout_drops_the_tokens_and_keeps_the_config() {
        let service = service();
        service.save(input("cliente")).await.unwrap();
        let mut stored = read(&service.credentials).await.unwrap().unwrap();
        stored.tokens = Some(Tokens {
            access_token: "acc".into(),
            refresh_token: None,
            expires_at: oauth::now_secs() + 3600,
        });
        write(&service.credentials, &stored).await.unwrap();
        let out = service.logout().await.unwrap();
        assert!(out.configured && !out.connected);
    }
}

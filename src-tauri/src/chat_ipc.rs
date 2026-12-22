//! Conversación con el proveedor elegido (solo panel).
//!
//! La configuración (familia, URL, modelo) vive en las preferencias; la clave,
//! en el almacén del SO bajo [`CREDENTIAL_REFERENCE`], y nunca vuelve a la UI.
//! La respuesta del modelo es texto no confiable: se guarda como mensaje del
//! asistente y no concede ninguna herramienta ni permiso.

use std::sync::{Arc, Mutex};

use boetos_provider::{
    CancellationToken, ChatDiagnostic, ChatMessage, ChatRole, ProviderError, ProviderKind,
};
use boetos_tasks::{
    ConversationRepository, MessageRole, PreferencesPatch, PreferencesRepository, SqliteRepository,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, ipc::Channel};
use zeroize::Zeroizing;

use crate::{
    contract::{
        CONVERSATION_MESSAGE_EVENT, ChatConfig, ChatConfigView, ChatFragment, ChatModelView,
        ChatProviderKind, PANEL_LABEL, WORKFLOWS_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    orchestrator::Orchestrator,
    shell,
};

/// Referencia fija de la clave del proveedor de conversación.
const CREDENTIAL_REFERENCE: &str = "chat-provider";
/// Turnos previos que se envían al modelo.
const HISTORY_LIMIT: usize = 40;
const MAX_MODEL_CHARS: usize = 200;
const MAX_URL_CHARS: usize = 2048;

type Reply<T> = Result<T, &'static str>;

/// Estado del módulo: repositorio, almacén de claves y la respuesta en curso.
pub struct ChatService {
    db: Arc<SqliteRepository>,
    credentials: Arc<CredentialStore>,
    active: Mutex<Option<CancellationToken>>,
}

/// Libera la respuesta en curso aunque el runtime descarte el futuro.
struct Lease<'a>(&'a Mutex<Option<CancellationToken>>);

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.lock() {
            active.take();
        }
    }
}

/// Registra el servicio; debe ir después de las credenciales y el repositorio.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let credentials = app.state::<DesktopCredentials>().store();
    app.manage(ChatService {
        db,
        credentials,
        active: Mutex::default(),
    });
    Ok(())
}

/// Segunda barrera además de la capability: la etiqueta proviene de Tauri.
fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

fn kind(kind: ChatProviderKind) -> ProviderKind {
    match kind {
        ChatProviderKind::OpenAi => ProviderKind::OpenAi,
        ChatProviderKind::Gemini => ProviderKind::Gemini,
        ChatProviderKind::Ollama => ProviderKind::Ollama,
        ChatProviderKind::Anthropic => ProviderKind::Anthropic,
        ChatProviderKind::Compatible => ProviderKind::Compatible,
    }
}

/// Errores estables hacia la UI, sin cuerpos remotos ni secretos.
pub(crate) fn failure(error: ProviderError) -> &'static str {
    match error {
        ProviderError::AuthRequired => "auth_required",
        ProviderError::UsageLimited { .. } => "usage_limited",
        ProviderError::ProviderTimeout => "timeout",
        ProviderError::Cancelled => "cancelled",
        ProviderError::InvalidConfiguration => "invalid_configuration",
        ProviderError::InvalidOutput => "invalid_output",
        _ => "unavailable",
    }
}

/// Errores de una respuesta de chat hacia la UI, más finos que [`failure`].
///
/// `failure` sirve al listado de modelos y a las claves; en el chat un
/// `InvalidOutput` o un `ProviderUnavailable` no pueden mostrar los textos de la
/// revisión ni del almacén de credenciales. Códigos propios (`chat_*`) distinguen
/// respuesta vacía, intento de llamar a una herramienta, bloqueo del proveedor,
/// stream ilegible, proveedor caído y contexto excedido; el resto sigue igual.
/// El motivo exacto (finishReason, etc.) va al registro, no por IPC.
pub(crate) fn chat_failure(error: ProviderError, diag: &ChatDiagnostic) -> &'static str {
    match error {
        ProviderError::InvalidOutput if diag.cause == Some("empty_reply") => {
            if diag.non_text_parts {
                "chat_tool_call"
            } else {
                "chat_empty_reply"
            }
        }
        ProviderError::InvalidOutput => "chat_unreadable",
        ProviderError::ContentRejected => "chat_blocked",
        ProviderError::ContextExceeded => "chat_context",
        ProviderError::ProviderUnavailable => "chat_unavailable",
        other => failure(other),
    }
}

/// Normaliza y valida la configuración sin usar la red.
fn normalize(config: &ChatConfig) -> Option<ChatConfig> {
    let config = ChatConfig {
        kind: config.kind,
        base_url: config.base_url.trim().trim_end_matches('/').to_owned(),
        model: config.model.trim().to_owned(),
    };
    let model_ok = config.model.chars().count() <= MAX_MODEL_CHARS
        && !config.model.chars().any(char::is_control);
    let url_ok = config.base_url.len() <= MAX_URL_CHARS
        && (!config.base_url.is_empty() || kind(config.kind).default_base_url().is_some());
    (model_ok && url_ok).then_some(config)
}

/// Proveedor listo para llamar: familia, URL, modelo por defecto y clave.
#[derive(Clone)]
pub(crate) struct Provider {
    pub kind: ProviderKind,
    pub base: Option<String>,
    pub model: String,
    pub secret: Option<Zeroizing<String>>,
}

impl ChatService {
    /// Configuración vigente más la clave; `not_configured` si falta el modelo.
    pub(crate) async fn provider(&self) -> Reply<Provider> {
        let config = self.config().await?.ok_or("not_configured")?;
        Ok(Provider {
            kind: kind(config.kind),
            base: (!config.base_url.is_empty()).then_some(config.base_url),
            model: config.model,
            secret: self.secret().await?,
        })
    }

    /// Configuración vigente, para los ajustes que consulta el agente.
    pub(crate) async fn current_config(&self) -> Reply<Option<ChatConfig>> {
        self.config().await
    }

    /// Cambia solo los campos dados de la configuración ya guardada y conserva la clave.
    /// Falla con `not_configured` si todavía no hay proveedor elegido (el agente no lo crea
    /// de cero: eso lo hace la persona en Ajustes) o con `invalid_input` si no se normaliza.
    pub(crate) async fn patch_config(
        &self,
        kind: Option<ChatProviderKind>,
        base_url: Option<String>,
        model: Option<String>,
    ) -> Reply<()> {
        let mut config = self.config().await?.ok_or("not_configured")?;
        if let Some(kind) = kind {
            config.kind = kind;
        }
        if let Some(base_url) = base_url {
            config.base_url = base_url;
        }
        if let Some(model) = model {
            config.model = model;
        }
        self.set_config(config, None).await.map(|_| ())
    }

    async fn config(&self) -> Reply<Option<ChatConfig>> {
        let preferences = self.db.load().await.map_err(|_| "storage")?;
        Ok(serde_json::from_value(preferences.chat).ok())
    }

    /// Lee la clave fuera de los hilos async; `None` si no hay.
    async fn secret(&self) -> Reply<Option<Zeroizing<String>>> {
        // Con una sesión OAuth iniciada, el token de acceso manda sobre la clave guardada.
        if let Some(token) = crate::oauth_ipc::access_secret(&self.credentials).await {
            return Ok(Some(token));
        }
        let store = Arc::clone(&self.credentials);
        tauri::async_runtime::spawn_blocking(move || {
            store
                .get(CREDENTIAL_REFERENCE)
                .map(|secret| secret.map(|s| Zeroizing::new(s.expose().to_owned())))
        })
        .await
        .map_err(|_| "unavailable")?
        .map_err(|_| "unavailable")
    }

    async fn view(&self) -> Reply<ChatConfigView> {
        Ok(ChatConfigView {
            config: self.config().await?,
            credential_saved: self.secret().await?.is_some(),
        })
    }

    /// Guarda la configuración; `secret` vacío o ausente conserva la clave previa.
    async fn set_config(
        &self,
        config: ChatConfig,
        secret: Option<String>,
    ) -> Reply<ChatConfigView> {
        let config = normalize(&config).ok_or("invalid_input")?;
        let secret = secret.map(Zeroizing::new).filter(|s| !s.is_empty());
        if let Some(secret) = secret {
            let store = Arc::clone(&self.credentials);
            tauri::async_runtime::spawn_blocking(move || store.set(CREDENTIAL_REFERENCE, &secret))
                .await
                .map_err(|_| "unavailable")?
                .map_err(|_| "invalid_secret")?;
        }
        self.db
            .update(&PreferencesPatch {
                chat: serde_json::to_value(&config).ok(),
                ..PreferencesPatch::default()
            })
            .await
            .map_err(|_| "storage")?;
        self.view().await
    }

    async fn list_models(&self, config: ChatConfig) -> Reply<Vec<ChatModelView>> {
        let secret = self.secret().await?;
        let base = (!config.base_url.is_empty()).then_some(config.base_url.as_str());
        let models = boetos_provider::list_models(
            kind(config.kind),
            base,
            secret.as_ref().map(|s| s.as_str()),
            &CancellationToken::new(),
        )
        .await
        .map_err(|error| {
            log_warn!(
                "chat: listado de modelos falló ({:?}): {error:?}",
                config.kind
            );
            failure(error)
        })?;
        Ok(models
            .into_iter()
            .map(|m| ChatModelView {
                id: m.id,
                display_name: m.display_name,
            })
            .collect())
    }
}

/// Devuelve la configuración y si hay clave guardada (nunca la clave).
#[tauri::command]
pub async fn chat_get_config(
    window: WebviewWindow,
    service: State<'_, ChatService>,
) -> Reply<ChatConfigView> {
    panel(window.label())?;
    service.view().await
}

/// Guarda familia, URL y modelo; `secret` reemplaza la clave si no está vacío.
#[tauri::command]
pub async fn chat_set_config(
    window: WebviewWindow,
    service: State<'_, ChatService>,
    config: ChatConfig,
    secret: Option<String>,
) -> Reply<ChatConfigView> {
    panel(window.label())?;
    service.set_config(config, secret).await
}

/// Pregunta al proveedor, con la clave guardada, qué modelos ofrece.
#[tauri::command]
pub async fn chat_list_models(
    window: WebviewWindow,
    service: State<'_, ChatService>,
    config: ChatConfig,
) -> Reply<Vec<ChatModelView>> {
    panel(window.label())?;
    service.list_models(config).await
}

/// Modelos del proveedor **guardado**, para elegir el `model` de `llm.call` en
/// la ventana de workflows. No recibe parámetros a propósito: `chat_list_models`
/// envía la clave guardada a la URL que le pasen, y esta ventana no debe elegir
/// destino.
///
/// # Errores
/// `"denied"` fuera de la ventana de workflows; `"not_configured"` sin
/// proveedor guardado; los códigos del proveedor si el listado falla.
#[tauri::command]
pub async fn workflow_list_models(
    window: WebviewWindow,
    service: State<'_, ChatService>,
) -> Reply<Vec<ChatModelView>> {
    if window.label() != WORKFLOWS_LABEL {
        return Err("denied");
    }
    let config = service.config().await?.ok_or("not_configured")?;
    service.list_models(config).await
}

/// Cancela la respuesta en curso, si la hay.
#[tauri::command]
pub fn chat_cancel(window: WebviewWindow, service: State<'_, ChatService>) -> Reply<()> {
    panel(window.label())?;
    if let Ok(active) = service.active.lock()
        && let Some(token) = active.as_ref()
    {
        token.cancel();
    }
    Ok(())
}

/// Responde al último mensaje de la conversación con el agente principal y
/// guarda la respuesta como mensaje del asistente; los fragmentos visibles
/// llegan por `fragments` mientras tanto. El agente puede delegar, programar y
/// guardar skills (ver `orchestrator`). Una sola respuesta a la vez (`busy`).
/// Un error no deja mensaje parcial.
#[tauri::command]
pub async fn chat_reply(
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, ChatService>,
    orchestrator: State<'_, Orchestrator>,
    conversation_id: String,
    fragments: Channel<ChatFragment>,
) -> Reply<boetos_tasks::Message> {
    panel(window.label())?;
    let cancel = CancellationToken::new();
    {
        let mut active = service.active.lock().map_err(|_| "unavailable")?;
        if active.is_some() {
            return Err("busy");
        }
        *active = Some(cancel.clone());
    }
    let _lease = Lease(&service.active);
    let history = service
        .db
        .messages(&conversation_id)
        .await
        .map_err(|_| "not_found")?;
    let skip = history.len().saturating_sub(HISTORY_LIMIT);
    let messages: Vec<ChatMessage> = history
        .iter()
        .skip(skip)
        .filter_map(|m| {
            let role = match m.role {
                MessageRole::User => ChatRole::User,
                MessageRole::Assistant => ChatRole::Assistant,
                MessageRole::System => return None,
            };
            Some(ChatMessage {
                role,
                content: m.content.clone(),
            })
        })
        .collect();
    let Some(last) = messages.last().filter(|m| m.role == ChatRole::User) else {
        return Err("invalid_input");
    };
    let content = last.content.clone();
    let agent = orchestrator.main_agent().await?;
    let notifier = orchestrator.inner().clone();
    tauri::async_runtime::spawn(async move { notifier.notify_message(&content).await });
    let text = orchestrator
        .converse_in(
            &agent,
            messages,
            None,
            Some(&conversation_id),
            &cancel,
            &mut |text: &str| {
                shell::report(fragments.send(ChatFragment {
                    text: text.to_owned(),
                }));
            },
        )
        .await?;
    log_info!("chat: respuesta de {} caracteres", text.chars().count());
    let message = service
        .db
        .append_message(&conversation_id, MessageRole::Assistant, &text)
        .await
        .map_err(|_| "storage")?;
    shell::report(app.emit_to(PANEL_LABEL, CONVERSATION_MESSAGE_EVENT, message.clone()));
    Ok(message)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn config(base_url: &str, model: &str, kind: ChatProviderKind) -> ChatConfig {
        ChatConfig {
            kind,
            base_url: base_url.into(),
            model: model.into(),
        }
    }

    #[test]
    fn only_the_panel_may_talk() {
        assert!(panel("avatar").is_err());
        assert!(panel("panel").is_ok());
    }

    #[test]
    fn normalize_trims_and_requires_a_url_for_compatible_providers() {
        let ok = normalize(&config(
            " http://127.0.0.1:1234/v1/ ",
            " m ",
            ChatProviderKind::Compatible,
        ))
        .unwrap();
        assert_eq!(
            (ok.base_url.as_str(), ok.model.as_str()),
            ("http://127.0.0.1:1234/v1", "m")
        );
        assert!(normalize(&config("", "m", ChatProviderKind::Compatible)).is_none());
        assert!(normalize(&config("", "m", ChatProviderKind::OpenAi)).is_some());
        assert!(normalize(&config("", "a\nb", ChatProviderKind::OpenAi)).is_none());
        assert!(
            normalize(&config(
                "",
                &"x".repeat(MAX_MODEL_CHARS + 1),
                ChatProviderKind::OpenAi
            ))
            .is_none()
        );
    }

    #[test]
    fn provider_errors_become_stable_codes() {
        assert_eq!(failure(ProviderError::AuthRequired), "auth_required");
        assert_eq!(
            failure(ProviderError::UsageLimited {
                retry_after_secs: Some(3)
            }),
            "usage_limited"
        );
        assert_eq!(failure(ProviderError::Cancelled), "cancelled");
    }

    #[test]
    fn chat_failures_are_told_apart() {
        let none = ChatDiagnostic::default();
        let empty = ChatDiagnostic {
            cause: Some("empty_reply"),
            ..ChatDiagnostic::default()
        };
        let tool = ChatDiagnostic {
            non_text_parts: true,
            ..empty.clone()
        };
        let code = |error, diag: &ChatDiagnostic| chat_failure(error, diag);
        assert_eq!(
            code(ProviderError::InvalidOutput, &empty),
            "chat_empty_reply"
        );
        assert_eq!(code(ProviderError::InvalidOutput, &tool), "chat_tool_call");
        assert_eq!(code(ProviderError::InvalidOutput, &none), "chat_unreadable");
        assert_eq!(code(ProviderError::ContentRejected, &none), "chat_blocked");
        assert_eq!(code(ProviderError::ContextExceeded, &none), "chat_context");
        assert_eq!(
            code(ProviderError::ProviderUnavailable, &none),
            "chat_unavailable"
        );
        assert_eq!(code(ProviderError::AuthRequired, &none), "auth_required");
        assert_eq!(code(ProviderError::ProviderTimeout, &none), "timeout");
    }
}

//! Conversación con el proveedor elegido (solo panel).
//!
//! La configuración (familia, URL, modelo) vive en las preferencias; la clave,
//! en el almacén del SO bajo [`CREDENTIAL_REFERENCE`], y nunca vuelve a la UI.
//! La respuesta del modelo es texto no confiable: se guarda como mensaje del
//! asistente y no concede ninguna herramienta ni permiso.

use std::sync::{Arc, Mutex};

use boetos_provider::{CancellationToken, ChatMessage, ChatRole, ProviderError, ProviderKind};
use boetos_tasks::{
    ConversationRepository, MessageRole, PREDEFINED_FAST_ID, PreferencesPatch,
    PreferencesRepository, SqliteRepository,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, ipc::Channel};
use zeroize::Zeroizing;

use crate::{
    contract::{
        CONVERSATION_MESSAGE_EVENT, ChatConfig, ChatConfigView, ChatFragment, ChatModelView,
        ChatProviderKind, PANEL_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    shell,
};

/// Referencia fija de la clave del proveedor de conversación.
const CREDENTIAL_REFERENCE: &str = "chat-provider";
/// Turnos previos que se envían al modelo.
const HISTORY_LIMIT: usize = 40;
const MAX_MODEL_CHARS: usize = 200;
const MAX_URL_CHARS: usize = 2048;
const BASE_PROMPT: &str = "Sos Boetos, un asistente de escritorio. Respondé de forma clara y breve en el idioma de la persona. No tenés herramientas disponibles en esta conversación: no afirmes haber ejecutado acciones.";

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
fn failure(error: ProviderError) -> &'static str {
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

impl ChatService {
    async fn config(&self) -> Reply<Option<ChatConfig>> {
        let preferences = self.db.load().await.map_err(|_| "storage")?;
        Ok(serde_json::from_value(preferences.chat).ok())
    }

    /// Lee la clave fuera de los hilos async; `None` si no hay.
    async fn secret(&self) -> Reply<Option<Zeroizing<String>>> {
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

    /// Instrucciones base más las skills asignadas al perfil rápido.
    async fn system_prompt(&self) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut prompt = BASE_PROMPT.to_owned();
        if let Ok(skills) = self.db.skill_context(PREDEFINED_FAST_ID, now).await {
            for skill in skills {
                prompt.push_str("\n\n## ");
                prompt.push_str(&skill.name);
                prompt.push('\n');
                prompt.push_str(&skill.instructions);
            }
        }
        prompt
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

/// Responde al último mensaje de la conversación y guarda la respuesta como
/// mensaje del asistente; los fragmentos llegan por `fragments` mientras tanto.
/// Una sola respuesta a la vez (`busy`). Un error no deja mensaje parcial.
#[tauri::command]
pub async fn chat_reply(
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, ChatService>,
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
    let config = service.config().await?.ok_or("not_configured")?;
    if config.model.is_empty() {
        return Err("not_configured");
    }
    let history = service
        .db
        .messages(&conversation_id)
        .await
        .map_err(|_| "not_found")?;
    let mut messages = vec![ChatMessage {
        role: ChatRole::System,
        content: service.system_prompt().await,
    }];
    let skip = history.len().saturating_sub(HISTORY_LIMIT);
    messages.extend(history.iter().skip(skip).filter_map(|m| {
        let role = match m.role {
            MessageRole::User => ChatRole::User,
            MessageRole::Assistant => ChatRole::Assistant,
            MessageRole::System => return None,
        };
        Some(ChatMessage {
            role,
            content: m.content.clone(),
        })
    }));
    if messages.last().is_none_or(|m| m.role != ChatRole::User) {
        return Err("invalid_input");
    }
    let secret = service.secret().await?;
    let base = (!config.base_url.is_empty()).then_some(config.base_url.as_str());
    let reply = boetos_provider::chat(
        kind(config.kind),
        base,
        secret.as_ref().map(|s| s.as_str()),
        &config.model,
        &messages,
        &cancel,
        &mut |text: &str| {
            shell::report(fragments.send(ChatFragment {
                text: text.to_owned(),
            }));
        },
    )
    .await
    .map_err(|error| {
        log_warn!(
            "chat: respuesta falló ({:?}, modelo {}): {error:?}",
            config.kind,
            config.model
        );
        failure(error)
    })?;
    log_info!(
        "chat: respuesta de {} caracteres, uso {:?}",
        reply.text.chars().count(),
        reply.usage
    );
    let message = service
        .db
        .append_message(&conversation_id, MessageRole::Assistant, &reply.text)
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
}

//! Conversación con el proveedor elegido (solo panel).
//!
//! La configuración (familia, URL, modelo) vive en las preferencias; cada familia tiene su
//! clave en el almacén del SO (`chat-key-<familia>`), que nunca vuelve a la UI y solo se envía
//! al destino para el que se guardó, aunque cambie la URL. La familia
//! `ChatGpt` no usa clave sino la sesión de la cuenta (ver `chatgpt_ipc`).
//! La respuesta del modelo es texto no confiable: se guarda como mensaje del
//! asistente y no concede ninguna herramienta ni permiso.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use boetos_provider::{
    CancellationToken, ChatDiagnostic, ChatMessage, ChatRole, ProviderError, ProviderKind,
};
use boetos_tasks::{
    AnswerContext, AnswerStatus, CHANGE_FENCE, Message, MessageRole, ModelUsage, PROPOSAL_FENCE,
    PreferencesPatch, PreferencesRepository, QUESTIONS_FENCE, RepositoryError, SqliteRepository,
    neutralize_reserved_fences,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, ipc::Channel};
use zeroize::Zeroizing;

use crate::{
    chatgpt_ipc::ChatGpt,
    contract::{
        CONVERSATION_MESSAGE_EVENT, ChatConfig, ChatConfigView, ChatFragment, ChatModelView,
        ChatProviderKind, PANEL_LABEL, SavedKeyView, WORKFLOWS_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::{CredentialStore, KeyFor, NOWHERE, destination},
    orchestrator::Orchestrator,
    shell,
};

/// Clave única que compartían todas las familias en versiones anteriores.
const LEGACY_REFERENCE: &str = "chat-provider";
/// Familias que se autentican con clave.
const KEY_KINDS: [ChatProviderKind; 5] = [
    ChatProviderKind::OpenAi,
    ChatProviderKind::Gemini,
    ChatProviderKind::Ollama,
    ChatProviderKind::Anthropic,
    ChatProviderKind::Compatible,
];
/// Turnos previos que se envían al modelo.
const HISTORY_LIMIT: usize = 40;
const MAX_MODEL_CHARS: usize = 200;
const MAX_URL_CHARS: usize = 2048;

type Reply<T> = Result<T, &'static str>;

/// Cada cuánto se entrega al panel lo que el modelo fue escribiendo: fluido a la vista y sin
/// redibujar la respuesta entera por cada palabra.
const FRAGMENTS_EVERY: Duration = Duration::from_millis(40);

/// Estado del módulo: repositorio, almacén de claves y las respuestas en curso, por chat.
pub struct ChatService {
    db: Arc<SqliteRepository>,
    credentials: Arc<CredentialStore>,
    account: Arc<ChatGpt>,
    active: Mutex<HashMap<String, CancellationToken>>,
    /// Las claves de versiones anteriores ya se repartieron y ataron a su destino.
    migrated: AtomicBool,
}

/// Libera la respuesta en curso aunque el runtime descarte el futuro.
pub(crate) struct Lease<'a> {
    active: &'a Mutex<HashMap<String, CancellationToken>>,
    conversation_id: String,
    cancel: CancellationToken,
}

impl Lease<'_> {
    /// El que detiene esta respuesta.
    pub(crate) fn token(&self) -> &CancellationToken {
        &self.cancel
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.active.lock() {
            active.remove(&self.conversation_id);
        }
    }
}

/// Registra el servicio; debe ir después de las credenciales y el repositorio.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let credentials = app.state::<DesktopCredentials>().store();
    let account = Arc::clone(app.state::<Arc<ChatGpt>>().inner());
    app.manage(ChatService {
        db,
        credentials,
        account,
        active: Mutex::default(),
        migrated: AtomicBool::new(false),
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
        ChatProviderKind::ChatGpt => ProviderKind::ChatGpt,
    }
}

/// Referencia de la clave de `kind`; la cuenta de ChatGPT no tiene.
fn key_reference(kind: ChatProviderKind) -> Option<&'static str> {
    Some(match kind {
        ChatProviderKind::OpenAi => "chat-key-open_ai",
        ChatProviderKind::Gemini => "chat-key-gemini",
        ChatProviderKind::Ollama => "chat-key-ollama",
        ChatProviderKind::Anthropic => "chat-key-anthropic",
        ChatProviderKind::Compatible => "chat-key-compatible",
        ChatProviderKind::ChatGpt => return None,
    })
}

/// Destino al que `config` envía su clave: el de su URL o el oficial de la familia.
fn config_destination(config: &ChatConfig) -> Option<String> {
    let url = Some(config.base_url.as_str())
        .filter(|url| !url.trim().is_empty())
        .or_else(|| kind(config.kind).default_base_url())?;
    destination(url)
}

/// Ata a un destino las claves guardadas por versiones anteriores, antes de que nada pueda
/// cambiar la URL: la familia configurada, al que venía usando; las demás, al oficial. Sin
/// destino oficial no se sabe para cuál era y hay que reescribirla.
fn bind_keys(store: &CredentialStore, saved: Option<&ChatConfig>) -> Reply<()> {
    for family in KEY_KINDS {
        let Some(reference) = key_reference(family) else {
            continue;
        };
        let target = match saved.filter(|config| config.kind == family) {
            Some(config) => config_destination(config),
            None => kind(family).default_base_url().and_then(destination),
        };
        store
            .bind(reference, target.as_deref().unwrap_or(NOWHERE))
            .map_err(|_| "unavailable")?;
    }
    Ok(())
}

/// La clave de `config` para enviarla a su dirección; `None` si no hay.
///
/// # Errores
/// `key_destination` si la guardada es de otro destino y la familia no funciona sin clave. Un
/// servidor propio (Ollama o compatible) puede no pedirla: ahí se sigue sin enviarla.
fn key_for(store: &CredentialStore, config: &ChatConfig) -> Reply<Option<Zeroizing<String>>> {
    let (Some(reference), Some(target)) = (key_reference(config.kind), config_destination(config))
    else {
        return Ok(None);
    };
    match store
        .get_for(reference, &target)
        .map_err(|_| "unavailable")?
    {
        KeyFor::Ready(secret) => Ok(Some(Zeroizing::new(secret.expose().to_owned()))),
        KeyFor::Elsewhere
            if !matches!(
                config.kind,
                ChatProviderKind::Ollama | ChatProviderKind::Compatible
            ) =>
        {
            Err("key_destination")
        }
        KeyFor::Elsewhere | KeyFor::Missing => Ok(None),
    }
}

/// Pasa la clave compartida de versiones anteriores a la familia configurada, que es con la que
/// se venía usando.
fn migrate_key(store: &CredentialStore, saved: ChatProviderKind) -> Reply<()> {
    let Some(reference) = key_reference(saved) else {
        return Ok(());
    };
    let unavailable = |_| "unavailable";
    let Some(legacy) = store.get(LEGACY_REFERENCE).map_err(unavailable)? else {
        return Ok(());
    };
    if store.get(reference).map_err(unavailable)?.is_none() {
        store.set(reference, legacy.expose()).map_err(unavailable)?;
    }
    store.delete(LEGACY_REFERENCE).map_err(unavailable)
}

/// Los rechazos de la cuenta de ChatGPT tienen mensajes propios: el resto queda igual.
pub(crate) fn account_code(kind: ProviderKind, code: &'static str) -> &'static str {
    if kind != ProviderKind::ChatGpt {
        return code;
    }
    match code {
        "auth_required" => "chatgpt_signed_out",
        "usage_limited" => "chatgpt_usage_limited",
        "account_not_eligible" => "chatgpt_not_eligible",
        "unavailable" | "chat_unavailable" | "provider_unavailable" => "chatgpt_unavailable",
        other => other,
    }
}

/// Errores estables hacia la UI, sin cuerpos remotos ni secretos.
pub(crate) fn failure(error: ProviderError) -> &'static str {
    match error {
        ProviderError::AuthRequired => "auth_required",
        ProviderError::AccountNotEligible => "account_not_eligible",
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
/// respuesta vacía, acción mal armada, bloqueo del proveedor,
/// stream ilegible, proveedor caído y contexto excedido; el resto sigue igual.
/// El motivo exacto (finishReason, etc.) va al registro, no por IPC.
pub(crate) fn chat_failure(error: ProviderError, diag: &ChatDiagnostic) -> &'static str {
    match error {
        ProviderError::InvalidOutput if diag.cause == Some("malformed_call") => "chat_tool_call",
        ProviderError::InvalidOutput if diag.cause == Some("empty_reply") => "chat_empty_reply",
        ProviderError::InvalidOutput if diag.cause == Some("incomplete") => "chat_incomplete",
        ProviderError::InvalidOutput => "chat_unreadable",
        ProviderError::ContentRejected => "chat_blocked",
        ProviderError::ContextExceeded => "chat_context",
        ProviderError::ProviderUnavailable => "chat_unavailable",
        other => failure(other),
    }
}

/// Normaliza y valida la configuración sin usar la red.
fn normalize(config: &ChatConfig) -> Option<ChatConfig> {
    // La cuenta de ChatGPT solo habla con OpenAI: no admite otra URL.
    let base_url = match config.kind {
        ChatProviderKind::ChatGpt => String::new(),
        _ => config.base_url.trim().trim_end_matches('/').to_owned(),
    };
    let config = ChatConfig {
        kind: config.kind,
        base_url,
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
    /// La sesión, si la familia es la cuenta de ChatGPT.
    pub account: Option<Arc<ChatGpt>>,
}

impl Provider {
    /// Cierra el ciclo de un pedido rechazado: si OpenAI no aceptó el token de la cuenta, la
    /// sesión se revisa (y se borra si terminó).
    pub(crate) async fn rejected(&self, error: ProviderError) {
        if error == ProviderError::AuthRequired
            && let Some(account) = &self.account
        {
            account.rejected().await;
        }
    }
}

impl ChatService {
    /// Devuelve los chats reservados por una respuesta, sin depender de quién la pidió.
    pub(crate) fn responding(&self) -> Vec<String> {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    /// Indica si `conversation_id` conserva su reserva, incluso mientras se está deteniendo.
    pub(crate) fn is_responding(&self, conversation_id: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(conversation_id)
    }

    /// Configuración vigente más la clave; `not_configured` si falta el modelo.
    pub(crate) async fn provider(&self) -> Reply<Provider> {
        let config = self.config().await?.ok_or("not_configured")?;
        let secret = self.secret(&config).await?;
        Ok(Provider {
            kind: kind(config.kind),
            base: (!config.base_url.is_empty()).then_some(config.base_url),
            model: config.model,
            secret,
            account: (config.kind == ChatProviderKind::ChatGpt).then(|| Arc::clone(&self.account)),
        })
    }

    /// Configuración vigente, para los ajustes que consulta el agente.
    pub(crate) async fn current_config(&self) -> Reply<Option<ChatConfig>> {
        self.config().await
    }

    /// Si la configuración vigente tiene una clave guardada que no se envía a su dirección.
    pub(crate) async fn key_withheld(&self) -> bool {
        self.view().await.is_ok_and(|view| {
            !view.credential_saved
                && view
                    .config
                    .is_some_and(|c| view.saved_keys.iter().any(|key| key.kind == c.kind))
        })
    }

    /// Cambia solo los campos dados de la configuración ya guardada. La clave no se toca: si
    /// cambia el destino, deja de enviarse hasta volver al suyo o que la persona escriba otra.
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

    /// Credencial para `config`: el token de la cuenta de ChatGPT o la clave de esa familia y
    /// ese destino (`None` si no hay).
    async fn secret(&self, config: &ChatConfig) -> Reply<Option<Zeroizing<String>>> {
        if key_reference(config.kind).is_none() {
            return self.account.access_token().await.map(Some);
        }
        self.migrate().await?;
        let (store, config) = (Arc::clone(&self.credentials), config.clone());
        tauri::async_runtime::spawn_blocking(move || key_for(&store, &config))
            .await
            .map_err(|_| "unavailable")?
    }

    /// Pone al día las claves de versiones anteriores, antes de que cambie la configuración.
    /// Una vez por arranque: las que se guardan después ya nacen con destino.
    async fn migrate(&self) -> Reply<()> {
        if self.migrated.load(Ordering::Acquire) {
            return Ok(());
        }
        let saved = self.config().await?;
        let store = Arc::clone(&self.credentials);
        tauri::async_runtime::spawn_blocking(move || {
            if let Some(config) = &saved {
                migrate_key(&store, config.kind)?;
            }
            bind_keys(&store, saved.as_ref())
        })
        .await
        .map_err(|_| "unavailable")??;
        self.migrated.store(true, Ordering::Release);
        Ok(())
    }

    async fn view(&self) -> Reply<ChatConfigView> {
        self.migrate().await?;
        let config = self.config().await?;
        let store = Arc::clone(&self.credentials);
        let saved_keys = tauri::async_runtime::spawn_blocking(move || {
            let mut saved = Vec::new();
            for kind in KEY_KINDS {
                if let Some(reference) = key_reference(kind)
                    && let Some(destination) =
                        store.bound_to(reference).map_err(|_| "unavailable")?
                {
                    saved.push(SavedKeyView { kind, destination });
                }
            }
            Ok::<_, &'static str>(saved)
        })
        .await
        .map_err(|_| "unavailable")??;
        Ok(ChatConfigView {
            credential_saved: config.as_ref().is_some_and(|c| {
                let target = config_destination(c);
                target.is_some()
                    && saved_keys
                        .iter()
                        .any(|key| key.kind == c.kind && key.destination == target)
            }),
            config,
            saved_keys,
        })
    }

    /// Borra la clave guardada de una familia. Borrar una que no existe no es un error.
    async fn forget_key(&self, kind: ChatProviderKind) -> Reply<ChatConfigView> {
        let reference = key_reference(kind).ok_or("invalid_input")?;
        self.migrate().await?;
        let store = Arc::clone(&self.credentials);
        tauri::async_runtime::spawn_blocking(move || store.delete(reference))
            .await
            .map_err(|_| "unavailable")?
            .map_err(|_| "unavailable")?;
        self.view().await
    }

    /// Guarda la configuración; `secret` vacío o ausente conserva la clave previa y su destino.
    async fn set_config(
        &self,
        config: ChatConfig,
        secret: Option<String>,
    ) -> Reply<ChatConfigView> {
        let config = normalize(&config).ok_or("invalid_input")?;
        self.migrate().await?;
        let secret = secret.map(Zeroizing::new).filter(|s| !s.is_empty());
        if let (Some(secret), Some(reference)) = (secret, key_reference(config.kind)) {
            let store = Arc::clone(&self.credentials);
            let target = config_destination(&config).ok_or("invalid_input")?;
            tauri::async_runtime::spawn_blocking(move || {
                store.set_for(reference, &target, &secret)
            })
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
        let config = normalize(&config).ok_or("invalid_input")?;
        let secret = self.secret(&config).await?;
        let base = (!config.base_url.is_empty()).then_some(config.base_url.as_str());
        let models = boetos_provider::list_models(
            kind(config.kind),
            base,
            secret.as_ref().map(|s| s.as_str()),
            &CancellationToken::new(),
        )
        .await;
        let models = match models {
            Ok(models) => models,
            Err(error) => {
                log_warn!(
                    "chat: listado de modelos falló ({:?}): {error:?}",
                    config.kind
                );
                if config.kind == ChatProviderKind::ChatGpt && error == ProviderError::AuthRequired
                {
                    self.account.rejected().await;
                }
                return Err(account_code(kind(config.kind), failure(error)));
            }
        };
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

/// Borra la clave guardada de una familia; no hay forma de leerla antes.
#[tauri::command]
pub async fn chat_forget_key(
    window: WebviewWindow,
    service: State<'_, ChatService>,
    kind: ChatProviderKind,
) -> Reply<ChatConfigView> {
    panel(window.label())?;
    service.forget_key(kind).await
}

/// Pregunta al proveedor, con la credencial guardada, qué modelos ofrece.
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
/// la ventana de workflows. No recibe parámetros a propósito: esta ventana no
/// elige destino.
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

/// Si el proveedor configurado respeta el tope de tokens de salida de `llm.call`; con la cuenta
/// de ChatGPT esa vía no admite enviarlo.
///
/// # Errores
/// `"denied"` fuera de la ventana de workflows.
#[tauri::command]
pub async fn workflow_output_cap(
    window: WebviewWindow,
    service: State<'_, ChatService>,
) -> Reply<bool> {
    if window.label() != WORKFLOWS_LABEL {
        return Err("denied");
    }
    Ok(service
        .config()
        .await?
        .is_none_or(|config| config.kind != ChatProviderKind::ChatGpt))
}

/// Cancela la respuesta en curso de ese chat y los comandos que esté corriendo, si los hay.
#[tauri::command]
pub fn chat_cancel(
    window: WebviewWindow,
    service: State<'_, ChatService>,
    orchestrator: State<'_, Orchestrator>,
    conversation_id: String,
) -> Reply<()> {
    panel(window.label())?;
    service.cancel(&conversation_id);
    orchestrator.stop_commands(&conversation_id);
    Ok(())
}

/// Responde al último mensaje de la conversación con el agente principal y
/// guarda la respuesta como mensaje del asistente; los fragmentos visibles
/// llegan por `fragments` mientras tanto. El agente puede delegar, programar y
/// guardar skills (ver `orchestrator`). Una sola respuesta a la vez por chat (`busy`);
/// los fragmentos viajan agrupados cada [`FRAGMENTS_EVERY`].
/// También devuelve el mensaje guardado al detenerse o fallar; el detalle técnico del proveedor,
/// si lo hay, viaja aparte. Un fallo de validación o de almacenamiento no guarda una respuesta.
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
    let lease = service.claim(&orchestrator, &conversation_id)?;
    service
        .answer(&app, &orchestrator, lease, None, &|fragment| {
            shell::report(fragments.send(fragment));
        })
        .await
}

/// Repite la pregunta de la última respuesta `previous_id` de ese chat, sin agregar
/// un mensaje de la persona ni ejecutar acciones. Un id obsoleto da `invalid_input`.
/// Devuelve la nueva versión persistida, incluso si se detuvo o falló.
#[tauri::command]
pub async fn chat_repeat(
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, ChatService>,
    orchestrator: State<'_, Orchestrator>,
    conversation_id: String,
    previous_id: String,
    fragments: Channel<ChatFragment>,
) -> Reply<Message> {
    panel(window.label())?;
    let lease = service.claim(&orchestrator, &conversation_id)?;
    service
        .answer(
            &app,
            &orchestrator,
            lease,
            Some(&previous_id),
            &|fragment| {
                shell::report(fragments.send(fragment));
            },
        )
        .await
}

/// Carga la pregunta y su contexto sin copiarla al historial local. Un intento original
/// exige una pregunta sin respuesta; repetir exige el id de la versión vigente.
async fn answer_context(
    db: &SqliteRepository,
    chat: &str,
    previous: Option<&str>,
) -> Reply<AnswerContext> {
    let context =
        db.answer_context(chat, HISTORY_LIMIT - 1)
            .await
            .map_err(|error| match error {
                RepositoryError::NotFound => "not_found",
                RepositoryError::InvalidInput => "invalid_input",
                _ => "storage",
            })?;
    if context.latest.as_ref().map(|message| message.id.as_str()) != previous {
        return Err("invalid_input");
    }
    Ok(context)
}

/// Guarda lo visible si la respuesta falló o se detuvo; los bloques del parcial
/// quedan inertes. Si el modelo terminó, guarda el resultado confirmado.
async fn persist_answer(
    db: &SqliteRepository,
    question: &Message,
    cancel: &CancellationToken,
    outcome: Reply<String>,
    partial: String,
) -> Reply<Message> {
    let (text, status) = match outcome {
        _ if cancel.is_cancelled() => (neutralize_reserved_fences(&partial), AnswerStatus::Stopped),
        Ok(text) => (text, AnswerStatus::Complete),
        Err("cancelled") => (neutralize_reserved_fences(&partial), AnswerStatus::Stopped),
        Err(code) => (
            neutralize_reserved_fences(&partial),
            AnswerStatus::Failed(code),
        ),
    };
    db.append_chat_answer(&question.conversation_id, &question.id, text, status)
        .await
        .map_err(|error| match error {
            RepositoryError::NotFound => "not_found",
            _ => "storage",
        })
}

impl ChatService {
    /// Reserva el chat para una respuesta; se libera al soltar lo devuelto.
    ///
    /// # Errores
    /// `busy` si ya se está respondiendo en ese chat.
    pub(crate) fn claim(
        &self,
        orchestrator: &Orchestrator,
        conversation_id: &str,
    ) -> Reply<Lease<'_>> {
        self.claim_under(&orchestrator.token(), conversation_id)
    }

    /// Como [`claim`](Self::claim), pero la respuesta y todo lo que arranque cuelgan de
    /// `owner`: cancelarlo los detiene aunque la reserva ya se haya soltado.
    ///
    /// # Errores
    /// `busy` si ya se está respondiendo en ese chat.
    pub(crate) fn claim_under(
        &self,
        owner: &CancellationToken,
        conversation_id: &str,
    ) -> Reply<Lease<'_>> {
        let cancel = owner.child_token();
        let mut active = self.active.lock().map_err(|_| "unavailable")?;
        if active.contains_key(conversation_id) {
            return Err("busy");
        }
        active.insert(conversation_id.to_owned(), cancel.clone());
        Ok(Lease {
            active: &self.active,
            conversation_id: conversation_id.to_owned(),
            cancel,
        })
    }

    /// Detiene la respuesta en curso de ese chat, si la hay.
    pub(crate) fn cancel(&self, conversation_id: &str) {
        if let Ok(active) = self.active.lock()
            && let Some(token) = active.get(conversation_id)
        {
            token.cancel();
        }
    }

    /// Responde al panel o a un celular vinculado, bajo la reserva `lease`. `previous`
    /// identifica una repetición explícita sin acciones; `fragments` recibe texto y detalle.
    /// Devuelve el mensaje terminal y lo anuncia al panel; propaga validación y almacenamiento.
    pub(crate) async fn answer(
        &self,
        app: &AppHandle,
        orchestrator: &Orchestrator,
        lease: Lease<'_>,
        previous: Option<&str>,
        fragments: &(dyn Fn(ChatFragment) + Send + Sync),
    ) -> Reply<Message> {
        let message = run_answer(
            &self.db,
            orchestrator,
            &lease.conversation_id,
            lease.token(),
            previous,
            fragments,
        )
        .await?;
        shell::report(app.emit_to(PANEL_LABEL, CONVERSATION_MESSAGE_EVENT, message.clone()));
        Ok(message)
    }
}

/// Ejecuta y guarda una respuesta de un chat ya reservado. `previous` activa la
/// repetición sin efectos; `cancel` detiene la ejecución y `fragments` recibe la vista
/// provisional. Devuelve el mensaje persistido o un error de validación/almacenamiento.
async fn run_answer(
    db: &SqliteRepository,
    orchestrator: &Orchestrator,
    conversation_id: &str,
    cancel: &CancellationToken,
    previous: Option<&str>,
    fragments: &(dyn Fn(ChatFragment) + Send + Sync),
) -> Reply<Message> {
    let AnswerContext {
        question, history, ..
    } = answer_context(db, conversation_id, previous).await?;
    let messages: Vec<_> = history
        .into_iter()
        .filter_map(|m| {
            let role = match m.role {
                MessageRole::User => ChatRole::User,
                MessageRole::Assistant => ChatRole::Assistant,
                MessageRole::System => return None,
            };
            Some(ChatMessage {
                role,
                content: m.content,
            })
        })
        .chain(std::iter::once(ChatMessage {
            role: ChatRole::User,
            content: question.content.clone(),
        }))
        .collect();
    let text_only = previous.is_some();
    let buffer = Mutex::new(String::new());
    let flush = || {
        let text = buffer.lock().map(|mut b| std::mem::take(&mut *b));
        if let Ok(text) = text
            && !text.is_empty()
        {
            fragments(ChatFragment { text, detail: None });
        }
    };
    let mut partial = String::new();
    let mut sink = |text: &str| {
        // Las tarjetas que crea el host solo valen dentro de una respuesta completa.
        if !matches!(
            text.trim_start().lines().next(),
            Some(QUESTIONS_FENCE | PROPOSAL_FENCE | CHANGE_FENCE)
        ) {
            partial.push_str(text);
        }
        if let Ok(mut buffer) = buffer.lock() {
            buffer.push_str(text);
        }
    };
    let mut spent = ModelUsage::default();
    let outcome = match orchestrator.main_agent().await {
        Ok(agent) => {
            if !text_only {
                let content = question.content.clone();
                let notifier = orchestrator.clone();
                tokio::spawn(async move { notifier.notify_message(&content).await });
            }
            let work = orchestrator.converse_counting(
                &agent,
                messages,
                None,
                Some(conversation_id),
                cancel,
                &mut sink,
                &mut spent,
                text_only,
            );
            tokio::pin!(work);
            let mut tick = tokio::time::interval(FRAGMENTS_EVERY);
            loop {
                tokio::select! {
                    done = &mut work => break done,
                    _ = tick.tick() => flush(),
                }
            }
        }
        Err(code) => Err(code),
    };
    flush();
    let detail = orchestrator.take_failure(conversation_id);
    if outcome.is_err() && !cancel.is_cancelled() && detail.is_some() {
        let text = String::new();
        fragments(ChatFragment { text, detail });
    }
    let message = persist_answer(db, &question, cancel, outcome, partial).await?;
    log_info!(
        "chat: respuesta de {} caracteres ({:?})",
        message.content.chars().count(),
        message.status
    );
    // La respuesta ya está a salvo: sin el registro del consumo igual vale.
    if let Err(error) = db.save_message_usage(message.id.clone(), spent).await {
        log_warn!("chat: no se guardó el consumo: {error}");
    }
    Ok(message)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::tests::{engine, fake_http_partial, fake_model};
    use boetos_tasks::{ConversationRepository, MessageStatus};

    const PARTIAL_SSE: &str =
        "data: {\"choices\":[{\"delta\":{\"content\":\"Texto recibido.\"}}]}\n\n";

    /// Abre un chat de prueba con un único mensaje de la persona.
    async fn question(db: &SqliteRepository) -> Message {
        let chat = db.create_conversation("Chat de prueba").await.unwrap();
        db.append_message(&chat.id, MessageRole::User, "Una sola pregunta")
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stopping_with_text_keeps_the_reply_after_reopening() {
        let base = fake_http_partial(|_| (200, PARTIAL_SSE.into(), 256), true).await;
        let (orchestrator, db, dir) = engine(base).await;
        let question = question(&db).await;
        let cancel = CancellationToken::new();
        let reply = tokio::time::timeout(
            Duration::from_secs(5),
            run_answer(
                &db,
                &orchestrator,
                &question.conversation_id,
                &cancel,
                None,
                &|fragment| {
                    if !fragment.text.is_empty() {
                        cancel.cancel();
                    }
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(reply.status, MessageStatus::Stopped);
        assert_eq!(reply.content, "Texto recibido.");
        drop(orchestrator);
        drop(db);
        let reopened = SqliteRepository::open(dir.0.join("t.sqlite"))
            .await
            .unwrap();
        assert_eq!(
            reopened.messages(&question.conversation_id).await.unwrap(),
            [question, reply]
        );
    }

    #[tokio::test]
    async fn stopping_before_any_text_keeps_an_empty_stopped_reply() {
        let (orchestrator, db, _dir) = engine(String::new()).await;
        let question = question(&db).await;
        let cancel = CancellationToken::new();
        cancel.cancel();
        let reply = run_answer(
            &db,
            &orchestrator,
            &question.conversation_id,
            &cancel,
            None,
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.status, MessageStatus::Stopped);
        assert!(reply.content.is_empty());
        assert_eq!(reply.reply_to, Some(question.id));
        assert_eq!(reply.error_code, None);
    }

    #[tokio::test]
    async fn a_network_disconnect_keeps_the_text_and_classifies_the_failure() {
        let base = fake_http_partial(|_| (200, PARTIAL_SSE.into(), 256), false).await;
        let (orchestrator, db, _dir) = engine(base).await;
        let question = question(&db).await;
        let reply = run_answer(
            &db,
            &orchestrator,
            &question.conversation_id,
            &CancellationToken::new(),
            None,
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.status, MessageStatus::Failed);
        assert_eq!(reply.content, "Texto recibido.");
        assert_eq!(reply.error_code.as_deref(), Some("chat_unavailable"));
        assert_eq!(
            db.messages(&question.conversation_id).await.unwrap(),
            [question, reply]
        );
    }

    #[tokio::test]
    async fn repeating_reuses_the_question_and_cannot_repeat_an_effect() {
        let base = fake_model(|body| {
            let request: serde_json::Value = serde_json::from_str(body).unwrap();
            let sent = request["messages"].as_array().unwrap();
            assert_eq!(sent.iter().filter(|m| m["content"] == "Una sola pregunta").count(), 1);
            assert!(!body.contains("Parcial anterior"));
            assert!(!body.contains("\"tools\""));
            "Nueva versión.\n\n```boetos-action\n{\"action\":\"remind\",\"text\":\"Duplicado\",\"at\":\"2030-01-01 09:00\"}\n```".into()
        })
        .await;
        let (orchestrator, db, _dir) = engine(base).await;
        let question = question(&db).await;
        let stopped = persist_answer(
            &db,
            &question,
            &CancellationToken::new(),
            Err("cancelled"),
            "Parcial anterior".into(),
        )
        .await
        .unwrap();
        let chat = &question.conversation_id;
        let cancel = CancellationToken::new();
        let reply = run_answer(
            &db,
            &orchestrator,
            chat,
            &cancel,
            Some(&stopped.id),
            &|_| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.status, MessageStatus::Complete);
        assert_eq!(reply.content, "Nueva versión.");
        assert!(orchestrator.reminders().await.unwrap().is_empty());
        let version = run_answer(&db, &orchestrator, chat, &cancel, Some(&reply.id), &|_| {})
            .await
            .unwrap();
        assert!(matches!(
            run_answer(&db, &orchestrator, chat, &cancel, Some(&reply.id), &|_| {}).await,
            Err("invalid_input")
        ));
        assert_eq!(
            db.messages(chat).await.unwrap(),
            [question, stopped, reply, version]
        );
    }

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
            cause: Some("malformed_call"),
            ..ChatDiagnostic::default()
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

    #[test]
    fn the_shared_key_moves_to_the_configured_family_only() {
        let store = CredentialStore::mock();
        store.set(LEGACY_REFERENCE, "clave-vieja").unwrap();
        // La cuenta de ChatGPT no hereda claves.
        migrate_key(&store, ChatProviderKind::ChatGpt).unwrap();
        assert!(store.get(LEGACY_REFERENCE).unwrap().is_some());
        migrate_key(&store, ChatProviderKind::Anthropic).unwrap();
        assert!(store.get(LEGACY_REFERENCE).unwrap().is_none());
        for kind in KEY_KINDS {
            let saved = store.get(key_reference(kind).unwrap()).unwrap();
            assert_eq!(
                saved.map(|s| s.expose().to_owned()),
                (kind == ChatProviderKind::Anthropic).then(|| "clave-vieja".to_owned()),
                "{kind:?}"
            );
        }
        assert!(key_reference(ChatProviderKind::ChatGpt).is_none());
    }

    #[test]
    fn a_new_address_never_receives_the_saved_key() {
        let store = CredentialStore::mock();
        let mut chosen = config("", "m", ChatProviderKind::OpenAi);
        store.set("chat-key-open_ai", "clave-vieja").unwrap();
        store.set("chat-key-anthropic", "clave-vieja").unwrap();
        store.set("chat-key-compatible", "clave-vieja").unwrap();
        bind_keys(&store, Some(&chosen)).unwrap();
        assert!(key_for(&store, &chosen).unwrap().is_some());
        // Otra ruta del mismo servidor sigue siendo el mismo destino.
        chosen.base_url = "https://api.openai.com/v2".into();
        assert!(key_for(&store, &chosen).unwrap().is_some());
        for elsewhere in ["https://malo.example.test/v1", "http://api.openai.com/v1"] {
            chosen.base_url = elsewhere.into();
            // Volver a atar, como en el próximo arranque, no la muda.
            bind_keys(&store, Some(&chosen)).unwrap();
            assert_eq!(key_for(&store, &chosen), Err("key_destination"));
        }
        chosen.base_url.clear();
        assert!(key_for(&store, &chosen).unwrap().is_some());
        // Las que no estaban en uso quedan en su destino oficial o en ninguno.
        let other = config(
            "https://malo.example.test",
            "m",
            ChatProviderKind::Anthropic,
        );
        assert_eq!(key_for(&store, &other), Err("key_destination"));
        let own = config("http://127.0.0.1:1234", "m", ChatProviderKind::Compatible);
        assert_eq!(key_for(&store, &own), Ok(None));
    }

    #[test]
    fn the_chatgpt_account_takes_no_url_and_has_its_own_messages() {
        let cleaned = normalize(&config(
            "https://proxy.example.test/v1",
            "gpt",
            ChatProviderKind::ChatGpt,
        ))
        .unwrap();
        assert_eq!(cleaned.base_url, "");
        for (generic, own) in [
            ("auth_required", "chatgpt_signed_out"),
            ("usage_limited", "chatgpt_usage_limited"),
            ("account_not_eligible", "chatgpt_not_eligible"),
            ("chat_unavailable", "chatgpt_unavailable"),
            ("timeout", "timeout"),
        ] {
            assert_eq!(account_code(ProviderKind::ChatGpt, generic), own);
            assert_eq!(account_code(ProviderKind::OpenAi, generic), generic);
        }
    }
}

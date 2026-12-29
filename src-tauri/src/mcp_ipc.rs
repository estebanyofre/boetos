//! Acciones manuales de confianza. El avatar y los proveedores no reciben este puerto.
use crate::{
    contract::{
        McpAction, McpApproval, McpAuditView, McpFolderView, McpResult, McpSandboxView,
        McpServerView, McpToolView, McpView, PANEL_LABEL,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
    data_dir,
    profile_ipc::load_model_options,
};
use boetos_provider::CancellationToken;
use boetos_tasks::{
    BEARER_SECRET, CatalogItem, CatalogKind, GatewayError, ISOLATION_AVAILABLE, MAX_SERVER_ENV,
    McpSandbox, McpServerDefinition, McpStdio, RepositoryError, SandboxFolder, SqliteRepository,
    ToolGateway, ToolPreview,
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State, WebviewWindow, ipc::Channel};
use tokio::sync::oneshot;
use uuid::Uuid;

type Reply<T> = Result<T, &'static str>;
pub struct McpService {
    gateway: Arc<ToolGateway>,
    credentials: Arc<CredentialStore>,
    active: Mutex<Option<Call>>,
    /// Servidores de los que ya se avisó que hay que volver a iniciar sesión.
    signed_out: SignedOut,
}

/// Recuerda de qué servidores ya se avisó, para que un workflow que corre cada media hora no
/// repita el aviso hasta que la sesión vuelva a andar.
#[derive(Default)]
pub(crate) struct SignedOut(Mutex<HashSet<String>>);

impl SignedOut {
    /// Registra si `item` pidió iniciar sesión. `true` si hay que avisarle a la persona.
    pub(crate) fn note(&self, item: &str, needs_sign_in: bool) -> bool {
        let Ok(mut told) = self.0.lock() else {
            return false;
        };
        if needs_sign_in {
            told.insert(item.to_owned())
        } else {
            told.remove(item);
            false
        }
    }
}
struct Call {
    token: String,
    approval: Option<oneshot::Sender<bool>>,
    cancel: CancellationToken,
}

/// Libera la única llamada incluso si el runtime descarta su futuro.
struct Lease<'a>(&'a Mutex<Option<Call>>);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.lock() {
            active.take();
        }
    }
}

/// Comparte el escritor y consulta el catálogo vigente en cada decisión.
/// `mcp` guarda la carpeta propia de cada servidor aislado.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    let root = data_dir::resolve(app)?;
    let dir = root.join("mcp");
    std::fs::create_dir_all(&dir)?;
    let models = root.join("modelos.json");
    let credentials = app.state::<DesktopCredentials>().store();
    let host_credentials = Arc::clone(&credentials);
    app.manage(McpService {
        gateway: Arc::new(
            ToolGateway::new(
                db,
                // Un servidor aislado puede no arrancar por la ruta, un permiso o el contenedor:
                // el motivo va al registro, que es donde la persona lo puede buscar.
                McpStdio::new(dir).with_diagnostic(Arc::new(|reason| {
                    log_warn!("mcp: un servidor no arrancó: {reason}");
                })),
                move || load_model_options(&models),
                || {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(u64::MAX, |d| d.as_secs())
                },
            )
            // Los secretos de cada servidor se leen del almacén del SO justo antes de la llamada.
            .with_secrets(Arc::new(move |item, index| {
                credentials
                    .get(&secret_ref(item, index))
                    .ok()
                    .flatten()
                    .map(|secret| secret.expose().to_owned())
            })),
        ),
        credentials: host_credentials,
        active: Mutex::default(),
        signed_out: SignedOut::default(),
    });
    Ok(())
}

/// Referencia del almacén de credenciales para el secreto `index` del servidor `item`
/// (posición en `secret_env`). Los ids son UUID en minúsculas, válidos como referencia.
pub fn secret_ref(item: &str, index: usize) -> String {
    format!("mcp-{item}-{index}")
}

impl McpService {
    /// La pasarela compartida con el motor de agentes.
    pub fn gateway(&self) -> Arc<ToolGateway> {
        Arc::clone(&self.gateway)
    }

    pub(crate) fn signed_out(&self) -> &SignedOut {
        &self.signed_out
    }
}

/// Segunda barrera además de la capability: la etiqueta proviene de Tauri.
fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Proyecta errores estables sin copiar rutas, argumentos ni mensajes remotos.
fn failure(error: GatewayError) -> &'static str {
    log_warn!("mcp: operación rechazada o fallida: {error:?}");
    match error {
        GatewayError::Denied => "denied",
        GatewayError::Declined => "declined",
        GatewayError::Cancelled => "cancelled",
        GatewayError::SignIn => "sign_in",
        GatewayError::Transport => "transport",
        GatewayError::Store(_) => "storage",
    }
}

/// Administra servidores registrados por el usuario y devuelve el estado persistido.
/// Solo Discover inicia un proceso; los identificadores nuevos los genera el host.
#[tauri::command]
pub async fn mcp_manage(
    window: WebviewWindow,
    service: State<'_, McpService>,
    request: McpAction,
) -> Reply<McpView> {
    panel(window.label())?;
    // El token de un servidor remoto va al almacén del SO y no vuelve a la vista.
    let token = match &request {
        McpAction::Register {
            token: Some(token), ..
        } if !token.trim().is_empty() => Some(token.trim().to_owned()),
        _ => None,
    };
    let removed = match &request {
        McpAction::Remove { id } => Some(id.clone()),
        _ => None,
    };
    let before: Vec<String> = if token.is_some() {
        service
            .gateway
            .servers()
            .await
            .map_err(|_| "storage")?
            .into_iter()
            .map(|(item, _)| item.id)
            .collect()
    } else {
        Vec::new()
    };
    let view = manage(&service.gateway, request).await?;
    if let Some(token) = token {
        let id = view
            .servers
            .iter()
            .map(|s| s.id.clone())
            .find(|id| !before.contains(id))
            .ok_or("storage")?;
        let store = Arc::clone(&service.credentials);
        let reference = secret_ref(&id, 0);
        let saved =
            tauri::async_runtime::spawn_blocking(move || store.set(&reference, &token)).await;
        if !matches!(saved, Ok(Ok(()))) {
            let _ = service.gateway.remove(id).await;
            return Err("storage");
        }
    }
    if let Some(id) = removed {
        let store = Arc::clone(&service.credentials);
        let _ = tauri::async_runtime::spawn_blocking(move || {
            for index in 0..MAX_SERVER_ENV {
                let _ = store.delete(&secret_ref(&id, index));
            }
        })
        .await;
    }
    Ok(view)
}

/// Los permisos elegidos en el panel, con las carpetas ya comprobadas.
///
/// # Errors
/// `bad_folder` si alguna carpeta no se puede permitir.
fn sandbox(gateway: &ToolGateway, view: Option<McpSandboxView>) -> Reply<Option<McpSandbox>> {
    let mut sandbox = view.map(|view| McpSandbox {
        network: view.network,
        folders: view
            .folders
            .into_iter()
            .map(|folder| SandboxFolder {
                path: folder.path.trim().to_owned(),
                write: folder.write,
            })
            .collect(),
    });
    gateway.settle(sandbox.as_mut()).map_err(|_| "bad_folder")?;
    Ok(sandbox)
}

/// Aplica una operación ya autorizada y devuelve servidores e historial sin depender de una ventana.
async fn manage(gateway: &ToolGateway, request: McpAction) -> Reply<McpView> {
    match request {
        McpAction::List => {}
        McpAction::Register {
            name,
            version,
            command,
            args,
            url,
            token,
            sandbox: isolation,
        } => {
            if name.chars().count() > 100
                || version.chars().count() > 50
                || name.chars().chain(version.chars()).any(char::is_control)
            {
                return Err("invalid");
            }
            let sandbox = sandbox(gateway, isolation)?;
            gateway
                .register(
                    CatalogItem {
                        id: Uuid::new_v4().to_string(),
                        name: name.trim().into(),
                        version: version.trim().into(),
                        kind: CatalogKind::McpServer,
                        read_only: false,
                    },
                    McpServerDefinition {
                        command,
                        args,
                        url,
                        sandbox,
                        secret_env: if token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                            vec![BEARER_SECRET.to_owned()]
                        } else {
                            Vec::new()
                        },
                        ..Default::default()
                    },
                )
                .await
                .map_err(|_| "invalid")?;
        }
        McpAction::Isolate {
            id,
            sandbox: isolation,
        } => {
            let sandbox = sandbox(gateway, isolation)?;
            gateway
                .set_sandbox(id, sandbox)
                .await
                .map_err(|error| match error {
                    RepositoryError::Storage(_) => "isolation",
                    RepositoryError::InvalidInput => "bad_folder",
                    _ => "stale",
                })?;
        }
        McpAction::Discover { id } => {
            gateway
                .refresh(id, &CancellationToken::new())
                .await
                .map_err(failure)?;
        }
        McpAction::Enable {
            id,
            descriptor,
            enabled,
        } => {
            gateway
                .set_enabled(
                    id,
                    serde_json::from_str(&descriptor).map_err(|_| "invalid")?,
                    enabled,
                )
                .await
                .map_err(|_| "stale")?;
        }
        McpAction::Remove { id } => gateway.remove(id).await.map_err(|_| "stale")?,
    }
    let mut servers = Vec::new();
    for (item, definition) in gateway.servers().await.map_err(|_| "storage")? {
        let mut tools = Vec::new();
        for (d, enabled) in gateway
            .tools(item.id.clone())
            .await
            .map_err(|_| "storage")?
        {
            tools.push(McpToolView {
                descriptor: serde_json::to_string(&d).map_err(|_| "storage")?,
                schema: serde_json::to_string_pretty(&d.input_schema).map_err(|_| "storage")?,
                name: d.name,
                description: d.description,
                enabled,
            });
        }
        servers.push(McpServerView {
            id: item.id,
            name: item.name,
            version: item.version,
            command: definition.command,
            args: definition.args,
            url: definition.url,
            sandbox: definition.sandbox.map(|sandbox| McpSandboxView {
                network: sandbox.network,
                folders: sandbox
                    .folders
                    .into_iter()
                    .map(|folder| McpFolderView {
                        path: folder.path,
                        write: folder.write,
                    })
                    .collect(),
            }),
            tools,
        });
    }
    let audit = gateway
        .audit(50)
        .await
        .map_err(|_| "storage")?
        .into_iter()
        .map(|r| McpAuditView {
            id: r.id,
            profile_id: r.profile_id,
            item_id: r.item_id,
            version: r.version,
            tool: r.tool,
            state: r.state,
            approved: r.approved,
            started_at: r.started_at,
        })
        .collect();
    Ok(McpView {
        isolation: ISOLATION_AVAILABLE,
        servers,
        audit,
    })
}

impl Call {
    /// Consume la confirmación una vez. Tras aprobar, solo acepta cancelar con el mismo token.
    fn respond(&mut self, token: &str, approve: bool) -> Reply<()> {
        if token != self.token {
            return Err("stale");
        }
        if let Some(reply) = self.approval.take() {
            reply.send(approve).map_err(|_| "stale")
        } else if !approve {
            self.cancel.cancel();
            Ok(())
        } else {
            Err("stale")
        }
    }
}

/// Resuelve el desafío sin aceptar argumentos nuevos ni permisos reutilizables.
#[tauri::command]
pub fn mcp_respond(
    window: WebviewWindow,
    service: State<'_, McpService>,
    token: String,
    approve: bool,
) -> Reply<()> {
    panel(window.label())?;
    service
        .active
        .lock()
        .map_err(|_| "storage")?
        .as_mut()
        .ok_or("stale")?
        .respond(&token, approve)
}

/// Ejecuta una llamada explícita con JSON de hasta 64 KiB. El canal recibe la
/// vista exacta del núcleo. Sin respuesta en 90 s o sin canal, se rechaza.
#[tauri::command]
pub async fn mcp_run(
    window: WebviewWindow,
    service: State<'_, McpService>,
    profile_id: String,
    item_id: String,
    tool: String,
    arguments: String,
    preview: Channel<McpApproval>,
) -> Reply<McpResult> {
    panel(window.label())?;
    run(&service, profile_id, item_id, tool, arguments, preview).await
}

/// Reserva la llamada hasta que el núcleo resuelva la aprobación o cancele la operación.
/// El texto JSON se valida antes de reservar el canal; un segundo envío devuelve `busy`.
async fn run(
    service: &McpService,
    profile_id: String,
    item_id: String,
    tool: String,
    arguments: String,
    preview: Channel<McpApproval>,
) -> Reply<McpResult> {
    if arguments.len() > 65536 {
        return Err("invalid");
    }
    let args: serde_json::Value = serde_json::from_str(&arguments).map_err(|_| "invalid")?;
    if !args.is_object() {
        return Err("invalid");
    }
    let token = Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    let (send, receive) = oneshot::channel();
    {
        let mut active = service.active.lock().map_err(|_| "storage")?;
        if active.is_some() {
            return Err("busy");
        }
        *active = Some(Call {
            token: token.clone(),
            approval: Some(send),
            cancel: cancel.clone(),
        });
    }
    let _lease = Lease(&service.active);
    let result = service
        .gateway
        .invoke(
            profile_id,
            item_id,
            tool,
            args,
            &cancel,
            async move |p: ToolPreview| {
                let message = McpApproval {
                    token,
                    profile_id: p.profile_id,
                    name: p.item.name,
                    version: p.item.version,
                    command: p.definition.command,
                    args: p.definition.args,
                    tool: p.descriptor.name,
                    arguments: p.arguments.to_string(),
                };
                preview.send(message).is_ok()
                    && matches!(
                        tokio::time::timeout(Duration::from_secs(90), receive).await,
                        Ok(Ok(true))
                    )
            },
        )
        .await
        .map_err(failure)?;
    Ok(McpResult {
        text: result.text(),
        is_error: result.is_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_tasks::{CatalogRepository, ModelOption, PREDEFINED_FAST_ID, ReasoningLevel};

    #[test]
    fn an_expired_session_is_announced_once_until_it_works_again() {
        let told = SignedOut::default();
        assert!(told.note("correo", true));
        assert!(!told.note("correo", true), "no se repite");
        assert!(told.note("agenda", true), "cada servidor avisa lo suyo");
        assert!(!told.note("correo", false));
        assert!(told.note("correo", true), "venció de nuevo");
    }

    #[tokio::test]
    async fn local_process_requires_a_real_channel_decision() {
        let dir = std::env::temp_dir().join(format!("boetos-mcp-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(SqliteRepository::open(dir.join("tasks.db")).await.unwrap());
        let service = McpService {
            gateway: Arc::new(ToolGateway::new(
                db.clone(),
                McpStdio::new(&dir),
                || {
                    vec![ModelOption {
                        provider_id: "local".into(),
                        model: "test".into(),
                        reasoning: vec![ReasoningLevel::Medium],
                    }]
                },
                || 100,
            )),
            credentials: Arc::new(crate::credentials::CredentialStore::mock()),
            signed_out: SignedOut::default(),
            active: Mutex::default(),
        };
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        let request = McpAction::Register {
            name: "Eco".into(),
            version: "1".into(),
            command: String::from_utf8(node.stdout).unwrap().trim().into(),
            args: vec![
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../crates/boetos-tasks/tests/mcp_fixture.cjs"
                )
                .into(),
                "ok".into(),
            ],
            url: None,
            token: None,
            sandbox: None,
        };
        let view = manage(&service.gateway, request).await.unwrap();
        let id = view.servers[0].id.clone();
        assert!(view.servers[0].tools.is_empty());
        let view = manage(&service.gateway, McpAction::Discover { id: id.clone() })
            .await
            .unwrap();
        let tool = &view.servers[0].tools[0];
        assert!(!tool.enabled);
        assert_eq!(tool.name, "echo");
        manage(
            &service.gateway,
            McpAction::Enable {
                id: id.clone(),
                descriptor: tool.descriptor.clone(),
                enabled: true,
            },
        )
        .await
        .unwrap();
        db.assign_item(PREDEFINED_FAST_ID, &id, 100).await.unwrap();
        let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
        let channel = Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected JSON")
            };
            send.send(serde_json::from_str::<serde_json::Value>(&text).unwrap())
                .unwrap();
            Ok(())
        });
        let call = run(
            &service,
            PREDEFINED_FAST_ID.into(),
            id,
            "echo".into(),
            r#"{"text":"hola"}"#.into(),
            channel,
        );
        let approve = async {
            let msg = receive.recv().await.unwrap();
            assert_eq!(msg["arguments"], r#"{"text":"hola"}"#);
            assert_eq!(msg["tool"], "echo");
            assert_eq!(service.gateway.audit(1).await.unwrap()[0].state, "pending");
            service
                .active
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .respond(msg["token"].as_str().unwrap(), true)
                .unwrap();
        };
        let (response, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(call, approve)
        })
        .await
        .unwrap();
        assert_eq!(response.unwrap().text, "hola");
        assert!(service.active.lock().unwrap().is_none());
        let view = manage(&service.gateway, McpAction::List).await.unwrap();
        assert_eq!(view.audit[0].state, "succeeded");
        assert!(view.audit[0].approved);
        drop(service);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
    /// Alta aislada, lectura del modo y rechazo de una carpeta que no se puede permitir.
    #[cfg(windows)]
    #[tokio::test]
    async fn the_panel_sets_and_reads_the_isolation_of_a_local_server() {
        let dir = std::env::temp_dir().join(format!("boetos-mcp-{}", Uuid::new_v4()));
        let servers = dir.join("datos").join("mcp");
        std::fs::create_dir_all(&servers).unwrap();
        let db = Arc::new(SqliteRepository::open(dir.join("tasks.db")).await.unwrap());
        let service = McpService {
            gateway: Arc::new(ToolGateway::new(
                db.clone(),
                McpStdio::new(&servers),
                Vec::new,
                || 100,
            )),
            credentials: Arc::new(crate::credentials::CredentialStore::mock()),
            signed_out: SignedOut::default(),
            active: Mutex::default(),
        };
        let notes = dir.join("notas");
        std::fs::create_dir_all(&notes).unwrap();
        // La app guarda la ruta real; la carpeta temporal puede venir con nombre corto (`RUNNER~1`).
        let notes = std::fs::canonicalize(&notes).unwrap();
        let notes = std::path::PathBuf::from(notes.to_string_lossy().trim_start_matches(r"\\?\"));
        let sandbox = |path: &std::path::Path, write| McpSandboxView {
            network: false,
            folders: vec![McpFolderView {
                path: path.to_string_lossy().into_owned(),
                write,
            }],
        };
        let register = |sandbox: Option<McpSandboxView>| McpAction::Register {
            name: "Eco".into(),
            version: "1".into(),
            command: "C:/Windows/System32/whoami.exe".into(),
            args: Vec::new(),
            url: None,
            token: None,
            sandbox,
        };
        // Una carpeta que no existe: nada queda registrado y se dice que es la carpeta.
        assert_eq!(
            manage(
                &service.gateway,
                register(Some(sandbox(&dir.join("falta"), false)))
            )
            .await,
            Err("bad_folder")
        );
        assert!(service.gateway.servers().await.unwrap().is_empty());
        let view = manage(&service.gateway, register(Some(sandbox(&notes, true))))
            .await
            .unwrap();
        let id = view.servers[0].id.clone();
        assert!(view.isolation);
        assert_eq!(view.servers[0].sandbox, Some(sandbox(&notes, true)));

        // Cambiar el modo deja el disco como estaba y se refleja al volver a listar.
        let view = manage(
            &service.gateway,
            McpAction::Isolate {
                id: id.clone(),
                sandbox: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(view.servers[0].sandbox, None);
        let view = manage(
            &service.gateway,
            McpAction::Isolate {
                id: id.clone(),
                sandbox: Some(McpSandboxView {
                    network: true,
                    folders: Vec::new(),
                }),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            view.servers[0].sandbox.as_ref().map(|s| s.network),
            Some(true)
        );
        assert_eq!(
            manage(
                &service.gateway,
                McpAction::Isolate {
                    id: "no-existe".into(),
                    sandbox: None,
                }
            )
            .await,
            Err("stale")
        );
        manage(&service.gateway, McpAction::Remove { id })
            .await
            .unwrap();
        drop(service);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_panel_can_answer_once() {
        assert!(panel("avatar").is_err());
        assert!(panel("panel").is_ok());
        let (tx, mut rx) = oneshot::channel();
        let mut call = Call {
            token: "one".into(),
            approval: Some(tx),
            cancel: CancellationToken::new(),
        };
        assert!(call.respond("other", true).is_err());
        assert!(rx.try_recv().is_err());
        call.respond("one", true).unwrap();
        assert!(rx.try_recv().unwrap());
        assert!(call.respond("one", true).is_err());
        assert!(!call.cancel.is_cancelled());
        call.respond("one", false).unwrap();
        assert!(call.cancel.is_cancelled());
    }
}

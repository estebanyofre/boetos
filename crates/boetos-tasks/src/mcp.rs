//! Cliente stdio: cada servidor corre aislado o en modo de confianza, según su definición.
mod folders;
mod http;
pub(crate) mod oauth;
#[cfg(windows)]
mod sandbox;
pub mod skills;
use crate::{
    McpSandbox, McpServerDefinition, SandboxFolder, ToolContent, ToolDescriptor, ToolOutcome,
    ToolTransport, TransportError as Error, is_tool_name, tools::Hidden,
};
pub use folders::{FolderError, allowed_folder};
pub use http::McpHttp;
pub use oauth::{SIGN_IN_TIMEOUT, SignInError, sign_in};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
    task::JoinHandle,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

const LIMIT: usize = 1024 * 1024;
/// Tope de las indicaciones de un servidor que se conservan.
const MAX_INSTRUCTIONS: usize = 4_000;
/// Plazo de arranque. `uvx` y `npx` descargan el servidor la primera vez, y eso solo puede
/// llevar medio minuto.
const INIT: Duration = Duration::from_secs(90);
/// Cuánto se espera a que la persona termine de iniciar sesión en el navegador.
const SIGN_IN: Duration = Duration::from_secs(5 * 60);

/// Variables del entorno de Boetos que un servidor local de confianza hereda. Ningún
/// secreto de Boetos viaja en ellas; las del servidor se suman aparte (`env`, `secrets`).
const INHERITED_ENV: &[&str] = &[
    "PATH",
    "PATHEXT",
    "ComSpec",
    "SystemDrive",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "USERNAME",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "TEMP",
    "TMP",
    "TMPDIR",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "LANG",
];

/// Transporte sin permisos propios. Cada operación abre una sesión independiente y la cierra
/// al terminar, salvo que el servidor quede esperando un inicio de sesión en el navegador
/// ([`ToolOutcome::awaits_sign_in`]): ese proceso sigue vivo unos minutos o hasta la próxima
/// llamada al mismo servidor.
/// Recibe el motivo cuando un servidor no arranca ([`McpStdio::with_diagnostic`]).
type Diagnostic = Arc<dyn Fn(&str) + Send + Sync>;

pub struct McpStdio {
    dir: PathBuf,
    init: Duration,
    request: Duration,
    /// Servidores que esperan un inicio de sesión, por comando y argumentos.
    waiting: Mutex<HashMap<String, JoinHandle<()>>>,
    diagnostic: Option<Diagnostic>,
}

/// Revisión sin negociación previa: cada petición lleva versión y capacidades en `_meta`.
pub(crate) const MODERN: &str = "2026-07-28";
/// Id de la sonda `server/discover`; una respuesta tardía suya se ignora.
pub(crate) const DISCOVER_ID: u64 = 100;
/// Errores propios de la revisión moderna: quien los envía no entiende `initialize`.
pub(crate) const MODERN_ERRORS: [i64; 3] = [-32020, -32021, -32022];

/// Lo que se supo del servidor al conectar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerInfo {
    /// Habla la revisión `2026-07-28`.
    pub modern: bool,
    /// Declara la extensión de skills.
    pub skills: bool,
    /// Indicaciones de uso escritas por el servidor. Texto externo, no confiable.
    pub instructions: Option<String>,
}

/// `_meta` obligatorio de una petición moderna.
pub(crate) fn with_meta(mut params: Value) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientInfo": {"name": "boetos", "version": env!("CARGO_PKG_VERSION")},
        "io.modelcontextprotocol/clientCapabilities": {"extensions": {skills::EXTENSION: {}}},
    });
    params
}

/// Un resultado moderno que no esté completo (por ejemplo, pide datos a la persona) no se admite.
pub(crate) fn complete(result: Value) -> Result<Value, Error> {
    match result.get("resultType").and_then(Value::as_str) {
        None | Some("complete") => Ok(result),
        _ => Err(invalid()),
    }
}

struct Channel {
    /// Lo que se tacha de cada respuesta. El lanzador aislado lo deja vacío y [`McpStdio::run`] lo completa.
    hidden: Hidden,
    modern: bool,
    /// Cuánto se espera la sonda antes de tratar al servidor como anterior.
    probe: Duration,
    info: ServerInfo,
    input: Box<dyn AsyncWrite + Unpin + Send>,
    output: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
}

/// Evita propagar respuestas, argumentos o diagnósticos privados en errores locales.
fn invalid() -> Error {
    Error::Protocol("mensaje MCP inválido o canal cerrado".into())
}

impl Channel {
    /// Envía un mensaje delimitado por LF; rechaza más de 1 MiB o un canal roto.
    async fn send(&mut self, msg: Value) -> Result<(), Error> {
        let mut bytes = serde_json::to_vec(&msg).map_err(|_| invalid())?;
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(|_| invalid())?;
        self.input.flush().await.map_err(|_| invalid())
    }

    /// Pide y devuelve el resultado JSON, o un error de protocolo o remoto, ya sin las claves
    /// del servidor.
    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Error> {
        let reply = self.exchange(id, method, params).await;
        self.hidden.reply(reply)
    }

    /// Espera el ID exacto sin aceptar solicitudes de capacidades del servidor.
    async fn exchange(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Error> {
        let params = if self.modern {
            with_meta(params)
        } else {
            params
        };
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        loop {
            let mut bytes = Vec::new();
            (&mut self.output)
                .take((LIMIT + 1) as u64)
                .read_until(b'\n', &mut bytes)
                .await
                .map_err(|_| invalid())?;
            if bytes.pop() != Some(b'\n') {
                return Err(invalid());
            }
            if bytes.is_empty() || bytes == b"\r" {
                continue;
            }
            let msg: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            if msg["jsonrpc"] != "2.0" {
                return Err(invalid());
            }
            if let Some(method) = msg.get("method") {
                if !method.is_string() || msg.get("result").is_some() || msg.get("error").is_some()
                {
                    return Err(invalid());
                }
                if let Some(key) = msg.get("id") {
                    self.send(json!({"jsonrpc":"2.0","id":key,"error":{"code":-32601,"message":"Method not found"}})).await?;
                }
                continue;
            }
            if msg["id"] != id {
                if msg["id"] == DISCOVER_ID {
                    continue;
                }
                return Err(invalid());
            }
            return match (msg.get("result"), msg.get("error")) {
                (Some(result), None) if result.is_object() => complete(result.clone()),
                (None, Some(err)) => Err(Error::Remote {
                    code: err["code"].as_i64().ok_or_else(invalid)?,
                    message: err["message"].as_str().ok_or_else(invalid)?.into(),
                }),
                _ => Err(invalid()),
            };
        }
    }

    /// Negocia versiones compatibles con herramientas; falla antes de enviar datos de usuario.
    async fn initialize(&mut self) -> Result<(), Error> {
        self.info = initialize_session(self).await?;
        Ok(())
    }

    /// Reúne hasta 16 páginas; una lista ambigua o truncada invalida el descubrimiento.
    async fn list(&mut self) -> Result<Vec<ToolDescriptor>, Error> {
        list_tools(self).await
    }

    /// Preserva bloques desconocidos como datos; rechaza textos y estados mal formados.
    async fn call(&mut self, name: &str, args: &Value) -> Result<ToolOutcome, Error> {
        call_tool(self, name, args).await
    }
}

impl Rpc for Channel {
    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Error> {
        Channel::rpc(self, id, method, params).await
    }

    async fn notify(&mut self, method: &str) -> Result<(), Error> {
        self.send(json!({"jsonrpc":"2.0","method":method})).await
    }

    async fn discover(&mut self) -> Result<Option<Value>, Error> {
        let probe = self.probe;
        let reply = timeout(
            probe,
            Channel::rpc(self, DISCOVER_ID, "server/discover", with_meta(json!({}))),
        )
        .await;
        match reply {
            Ok(Ok(result)) => {
                self.modern = true;
                Ok(Some(result))
            }
            Ok(Err(Error::Remote { code, message })) if MODERN_ERRORS.contains(&code) => {
                Err(Error::Remote { code, message })
            }
            // Cualquier otro error, o silencio: es un servidor anterior.
            Ok(Err(Error::Remote { .. })) | Err(_) => Ok(None),
            Ok(Err(error)) => Err(error),
        }
    }
}

/// Lo mínimo que el protocolo MCP necesita de un transporte: una petición con
/// respuesta por id y una notificación sin respuesta. Lo implementan stdio y HTTP.
pub(crate) trait Rpc {
    /// Envía la petición y devuelve su `result`, o el error JSON-RPC o de protocolo.
    async fn rpc(&mut self, id: u64, method: &str, params: Value) -> Result<Value, Error>;
    /// Envía una notificación (sin id, sin respuesta).
    async fn notify(&mut self, method: &str) -> Result<(), Error>;
    /// Sondea `server/discover`. `Some` si el servidor es moderno (y desde entonces cada
    /// petición lleva `_meta`); `None` si hay que negociar con `initialize`.
    async fn discover(&mut self) -> Result<Option<Value>, Error>;
}

/// Mensaje de protocolo inválido o canal cerrado, sin detalles que puedan filtrar datos.
pub(crate) fn protocol_error() -> Error {
    invalid()
}

/// Negocia la versión y las capacidades; exige la capacidad `tools`.
pub(crate) async fn initialize_session<R: Rpc>(rpc: &mut R) -> Result<ServerInfo, Error> {
    let instructions = |result: &Value| {
        result["instructions"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| text.chars().take(MAX_INSTRUCTIONS).collect())
    };
    if let Some(found) = rpc.discover().await? {
        let supported = found["supportedVersions"]
            .as_array()
            .is_some_and(|all| all.iter().any(|v| v == MODERN));
        if !supported || !found["capabilities"]["tools"].is_object() {
            return Err(invalid());
        }
        return Ok(ServerInfo {
            modern: true,
            skills: found["capabilities"]["extensions"][skills::EXTENSION].is_object(),
            instructions: instructions(&found),
        });
    }
    let result=rpc.rpc(1,"initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"boetos","version":env!("CARGO_PKG_VERSION")}})).await?;
    if !matches!(
        result["protocolVersion"].as_str(),
        Some("2025-06-18" | "2025-03-26" | "2024-11-05")
    ) || !result["capabilities"]["tools"].is_object()
    {
        return Err(invalid());
    }
    rpc.notify("notifications/initialized").await?;
    Ok(ServerInfo {
        instructions: instructions(&result),
        ..Default::default()
    })
}

/// Reúne hasta 16 páginas de `tools/list`; una lista ambigua o truncada es un error.
pub(crate) async fn list_tools<R: Rpc>(rpc: &mut R) -> Result<Vec<ToolDescriptor>, Error> {
    let mut params = json!({});
    let mut names = HashSet::new();
    let mut tools = Vec::new();
    for id in 2..18 {
        let mut page = rpc.rpc(id, "tools/list", params).await?;
        let items: Vec<ToolDescriptor> =
            serde_json::from_value(page["tools"].take()).map_err(|_| invalid())?;
        for item in items {
            if !is_tool_name(&item.name)
                || !names.insert(item.name.clone())
                || item.input_schema["type"] != "object"
            {
                return Err(invalid());
            }
            tools.push(item);
        }
        match page.get("nextCursor") {
            None => return Ok(tools),
            Some(Value::String(cursor)) if !cursor.is_empty() => params = json!({"cursor":cursor}),
            _ => return Err(invalid()),
        }
    }
    Err(invalid())
}

/// Llama a una herramienta; preserva bloques desconocidos como datos.
pub(crate) async fn call_tool<R: Rpc>(
    rpc: &mut R,
    name: &str,
    args: &Value,
) -> Result<ToolOutcome, Error> {
    let result = rpc
        .rpc(18, "tools/call", json!({"name":name,"arguments":args}))
        .await?;
    let is_error = match result.get("isError") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(invalid)?,
    };
    let mut content = Vec::new();
    let blocks = result["content"].as_array().ok_or_else(invalid)?;
    // Algunos servidores mandan el resultado solo como estructura.
    if blocks.is_empty()
        && let Some(data) = result.get("structuredContent")
    {
        content.push(ToolContent::Text {
            text: data.to_string(),
        });
    }
    for block in blocks {
        let kind = block["type"].as_str().ok_or_else(invalid)?;
        content.push(if kind == "text" {
            ToolContent::Text {
                text: block["text"].as_str().ok_or_else(invalid)?.into(),
            }
        } else {
            let mut data = block.as_object().ok_or_else(invalid)?.clone();
            data.remove("type");
            ToolContent::Other {
                kind: kind.into(),
                data: Value::Object(data),
            }
        });
    }
    Ok(ToolOutcome { is_error, content })
}
/// Lee un recurso con `resources/read`. El texto queda como texto; los binarios,
/// como bloques `blob` sin interpretar.
pub(crate) async fn read_resource<R: Rpc>(rpc: &mut R, uri: &str) -> Result<ToolOutcome, Error> {
    let result = rpc.rpc(19, "resources/read", json!({ "uri": uri })).await?;
    let mut content = Vec::new();
    for block in result["contents"].as_array().ok_or_else(invalid)? {
        content.push(match block.get("text") {
            Some(text) => ToolContent::Text {
                text: text.as_str().ok_or_else(invalid)?.into(),
            },
            None if block["blob"].is_string() => ToolContent::Other {
                kind: "blob".into(),
                data: block.clone(),
            },
            None => return Err(invalid()),
        });
    }
    Ok(ToolOutcome {
        is_error: false,
        content,
    })
}

impl McpStdio {
    /// Usa un directorio existente y plazos de 90 s para arrancar y 60 s para operar.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::with_timeouts(dir, INIT, Duration::from_secs(60))
    }

    /// Fija plazos independientes; el de petición cubre todas las páginas juntas.
    pub fn with_timeouts(dir: impl Into<PathBuf>, init: Duration, request: Duration) -> Self {
        Self {
            dir: dir.into(),
            init,
            request,
            waiting: Mutex::default(),
            diagnostic: None,
        }
    }

    /// Conecta un diagnóstico: `note` recibe el motivo, escrito por Boetos, cada vez que un
    /// servidor no arranca. Es para el registro de la app: sin esto, la pasarela solo dice
    /// «falló el transporte» y nadie puede saber si fue la ruta, un permiso o el contenedor.
    pub fn with_diagnostic(mut self, note: Diagnostic) -> Self {
        self.diagnostic = Some(note);
        self
    }

    fn waiting_key(server: &McpServerDefinition) -> String {
        format!("{}\0{}", server.command, server.args.join("\0"))
    }

    /// Comprueba las carpetas permitidas y deja su ruta real. La carpeta de datos de Boetos es la
    /// que contiene a la de este transporte.
    ///
    /// # Errors
    /// El motivo de la primera carpeta que no se puede permitir.
    pub(crate) fn settle(&self, sandbox: &mut McpSandbox) -> Result<(), FolderError> {
        let data = self.dir.parent().unwrap_or(&self.dir);
        for folder in &mut sandbox.folders {
            folder.path = allowed_folder(Path::new(&folder.path), data)?
                .to_string_lossy()
                .into_owned();
        }
        Ok(())
    }

    /// Aplica en el disco las carpetas permitidas de `server`, para que lo que muestra la app sea
    /// lo que hay desde ese momento y no solo cuando el servidor arranca.
    ///
    /// # Errors
    /// Si alguna carpeta existe y no se pudo abrir: el servidor no la va a poder usar.
    pub(crate) async fn grant_folders(
        &self,
        server: &McpServerDefinition,
        sandbox: &McpSandbox,
    ) -> Result<(), Error> {
        #[cfg(windows)]
        if !sandbox.folders.is_empty() {
            let (item, folders) = (server.item.clone(), sandbox.folders.clone());
            return tokio::task::spawn_blocking(move || sandbox::grant(&item, &folders))
                .await
                .map_err(|_| Error::Spawn("no se abrió la carpeta".into()))?
                .map_err(|e| Error::Spawn(e.to_string()));
        }
        #[cfg(not(windows))]
        let _ = (server, sandbox);
        Ok(())
    }

    /// Retira del disco el permiso de `server` sobre `folders` y, si `entry`, sobre su propio
    /// archivo. Antes cierra lo que le quedara abierto.
    ///
    /// # Errors
    /// Si algo existe y no se pudo cambiar: todavía lo puede usar.
    pub(crate) async fn revoke_folders(
        &self,
        server: &McpServerDefinition,
        folders: Vec<SandboxFolder>,
        entry: bool,
    ) -> Result<(), Error> {
        self.release(server).await;
        #[cfg(windows)]
        if entry || !folders.is_empty() {
            let (item, definition) = (server.item.clone(), server.clone());
            let revoke = move || -> std::io::Result<()> {
                sandbox::release(&item, &folders)?;
                if entry {
                    sandbox::release_entry(&item, &definition)?;
                }
                Ok(())
            };
            return tokio::task::spawn_blocking(revoke)
                .await
                .map_err(|_| Error::Spawn("no se retiró el permiso".into()))?
                .map_err(|e| Error::Spawn(e.to_string()));
        }
        #[cfg(not(windows))]
        let _ = (folders, entry);
        Ok(())
    }

    /// Borra lo que un servidor dado de baja dejó en el equipo: permisos, contenedor y carpeta.
    /// Lo que no se pueda borrar queda sin uso, porque su identidad ya no existe.
    pub(crate) async fn forget(&self, server: &McpServerDefinition) {
        let folders = server.sandbox.clone().unwrap_or_default().folders;
        let _ = self.revoke_folders(server, folders, true).await;
        #[cfg(windows)]
        {
            let (item, home) = (server.item.clone(), self.dir.join(&server.item));
            let _ = tokio::task::spawn_blocking(move || {
                sandbox::forget(&item);
                if !item.is_empty() {
                    let _ = std::fs::remove_dir_all(home);
                }
            })
            .await;
        }
    }

    /// Cierra el proceso que esperaba un inicio de sesión: quien llama de nuevo ya terminó o
    /// empieza otro, y los dos usarían el mismo puerto local.
    async fn release(&self, server: &McpServerDefinition) {
        let held = self
            .waiting
            .lock()
            .ok()
            .and_then(|mut waiting| waiting.remove(&Self::waiting_key(server)));
        if let Some(held) = held {
            held.abort();
            let _ = held.await;
        }
    }

    /// Mantiene vivo un servidor hasta [`SIGN_IN`] o hasta que termine solo. Lo que escriba
    /// mientras tanto se descarta.
    fn hold(&self, server: &McpServerDefinition, child: Child, channel: Channel) {
        let held = tokio::spawn(async move {
            let _child = child;
            // La entrada se retiene a propósito: al cerrarse, el servidor termina.
            let Channel {
                input: _input,
                mut output,
                ..
            } = channel;
            let _ = timeout(
                SIGN_IN,
                tokio::io::copy(&mut output, &mut tokio::io::sink()),
            )
            .await;
        });
        if let Ok(mut waiting) = self.waiting.lock()
            && let Some(old) = waiting.insert(Self::waiting_key(server), held)
        {
            old.abort();
        }
    }

    /// Comprueba el descriptor en el mismo proceso que recibe los argumentos.
    /// El host revalida el permiso tras negociar. Si falla, no envía tools/call.
    pub(crate) async fn checked_call(
        &self,
        server: &McpServerDefinition,
        expected: &ToolDescriptor,
        args: &Value,
        cancel: &CancellationToken,
        authorize: impl AsyncFnOnce(bool) -> bool,
    ) -> Result<ToolOutcome, Error> {
        self.release(server).await;
        self.run(
            server,
            cancel,
            ToolOutcome::awaits_sign_in,
            async |channel| {
                let matches = channel.list().await?.iter().any(|item| item == expected);
                if !authorize(matches).await || !matches || cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                channel.call(&expected.name, args).await
            },
        )
        .await
    }

    /// Lee `uri`. El host revalida el permiso tras negociar; si falla, no pide nada.
    pub(crate) async fn checked_read(
        &self,
        server: &McpServerDefinition,
        uri: &str,
        cancel: &CancellationToken,
        authorize: impl AsyncFnOnce() -> bool,
    ) -> Result<ToolOutcome, Error> {
        self.run(
            server,
            cancel,
            |_| false,
            async |channel| {
                if !authorize().await || cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                read_resource(channel, uri).await
            },
        )
        .await
    }

    /// Negocia y ejecuta bajo los mismos plazos en ambos transportes. Cancelar o
    /// soltar el futuro descarta el canal y la guarda de proceso del llamador.
    async fn exchange<R>(
        &self,
        channel: &mut Channel,
        cancel: &CancellationToken,
        op: impl AsyncFnOnce(&mut Channel) -> Result<R, Error>,
    ) -> Result<R, Error> {
        tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(Error::Cancelled),
            result=async{
                timeout(self.init,channel.initialize()).await.map_err(|_|Error::Timeout)??;
                timeout(self.request,op(channel)).await.map_err(|_|Error::Timeout)?
            }=>result,
        }
    }

    /// Conecta y devuelve lo que el servidor dijo de sí mismo.
    pub(crate) async fn info(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<ServerInfo, Error> {
        self.run(
            server,
            cancel,
            |_| false,
            async |channel| Ok(channel.info.clone()),
        )
        .await
    }

    /// Una petición de skills (`skills/*`, `resources/read`) si el servidor declara la extensión.
    pub(crate) async fn skill_request(
        &self,
        server: &McpServerDefinition,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, Error> {
        self.run(
            server,
            cancel,
            |_| false,
            async |channel| {
                if !channel.info.skills {
                    return Err(Error::Protocol("el servidor no publica skills".into()));
                }
                channel.rpc(20, method, params).await
            },
        )
        .await
    }

    /// Abre un ejecutable absoluto sin heredar el entorno. Con `sandbox` corre aislado o no corre:
    /// el modo de confianza nunca se usa como recuperación de errores, y solo controla al hijo
    /// directo. Si `keep` acepta el resultado, el proceso de confianza queda vivo
    /// ([`hold`](Self::hold)); uno aislado se cierra siempre.
    async fn run<R>(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
        keep: impl FnOnce(&R) -> bool,
        op: impl AsyncFnOnce(&mut Channel) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let result = self.start(server, cancel, keep, op).await;
        // Un servidor que no arranca se explica en el registro. El motivo lo escribe Boetos
        // (ruta, permiso, contenedor): nunca texto que haya venido de un servidor.
        if let Err(Error::Spawn(reason)) = &result
            && let Some(note) = &self.diagnostic
        {
            note(reason);
        }
        result
    }

    async fn start<R>(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
        keep: impl FnOnce(&R) -> bool,
        op: impl AsyncFnOnce(&mut Channel) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let path = Path::new(&server.command);
        if server.validate().is_err() || !path.is_absolute() {
            return Err(Error::Spawn("se requiere una ruta absoluta válida".into()));
        }
        if server.sandbox.is_some() {
            #[cfg(not(windows))]
            return Err(Error::Spawn("aislamiento no disponible".into()));
            #[cfg(windows)]
            {
                let dir = self.dir.clone();
                let definition = server.clone();
                let token = cancel.child_token();
                let _stop = token.clone().drop_guard();
                let launch =
                    tokio::task::spawn_blocking(move || sandbox::launch(&dir, &definition, &token));
                let (mut channel, _job) = tokio::select! {
                    biased;
                    _=cancel.cancelled()=>return Err(Error::Cancelled),
                    result=timeout(self.init,launch)=>result.map_err(|_|Error::Timeout)?
                        .map_err(|_|Error::Spawn("falló el lanzador".into()))?
                        .map_err(|e|Error::Spawn(e.to_string()))?,
                };
                channel.probe = self.init * 2 / 3;
                channel.hidden = Hidden::new(server, None);
                return self.exchange(&mut channel, cancel, op).await;
            }
        }
        let mut cmd = Command::new(path);
        cmd.env_clear();
        // Modo de confianza: el servidor corre con los permisos de la persona, así que
        // recibe lo mínimo para ubicar programas y carpetas de usuario (los lanzadores de
        // Node, Python o uv lo necesitan), no el resto del entorno de Boetos.
        for name in INHERITED_ENV {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        for (name, value) in &server.env {
            cmd.env(name, value);
        }
        for (name, value) in &server.secrets {
            cmd.env(name, value);
        }
        #[cfg(windows)]
        {
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            {
                return Err(Error::Spawn("se requiere un ejecutable .exe".into()));
            }
            cmd.creation_flags(0x08000000);
            if let Some(root) = std::env::var_os("SystemRoot") {
                cmd.env("SystemRoot", root);
            }
        }
        let mut child = cmd
            .args(&server.args)
            .current_dir(&self.dir)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Spawn(e.to_string()))?;
        let mut channel = Channel {
            hidden: Hidden::new(server, None),
            modern: false,
            probe: self.init * 2 / 3,
            info: ServerInfo::default(),
            input: Box::new(child.stdin.take().ok_or_else(invalid)?),
            output: BufReader::new(Box::new(child.stdout.take().ok_or_else(invalid)?)),
        };
        let result = self.exchange(&mut channel, cancel, op).await;
        if result.as_ref().is_ok_and(keep) {
            self.hold(server, child, channel);
        } else {
            drop(channel);
            let _ = child.kill().await;
        }
        result
    }
}

#[async_trait::async_trait]
impl ToolTransport for McpStdio {
    async fn list_tools(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, Error> {
        self.run(server, cancel, |_| false, Channel::list).await
    }
    async fn call_tool(
        &self,
        server: &McpServerDefinition,
        tool: &str,
        arguments: &Value,
        cancel: &CancellationToken,
    ) -> Result<ToolOutcome, Error> {
        if !is_tool_name(tool) || !arguments.is_object() {
            return Err(invalid());
        }
        self.release(server).await;
        self.run(
            server,
            cancel,
            ToolOutcome::awaits_sign_in,
            async |channel| channel.call(tool, arguments).await,
        )
        .await
    }
}

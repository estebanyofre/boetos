//! Pasarela de servidores MCP: decide qué se puede llamar. Lo que el proceso de un servidor local
//! puede tocar lo limita su aislamiento (`mcp/sandbox.rs`), no este módulo.
use super::*;
use crate::skills::SkillEntry;
use crate::{
    CatalogKind, ISOLATION_AVAILABLE, McpHttp, McpSandbox, McpServerDefinition, McpStdio,
    PREDEFINED_FAST_ID, SandboxFolder, ToolDescriptor, ToolOutcome, ToolTransport, TransportError,
    is_item_id, is_profile_id, is_tool_name, predefined_profiles,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error(transparent)]
    Store(#[from] RepositoryError),
    #[error("permiso ausente o revocado")]
    Denied,
    #[error("sin confirmación del usuario")]
    Declined,
    #[error("operación cancelada")]
    Cancelled,
    #[error("hay que iniciar sesión en el servidor MCP")]
    SignIn,
    #[error("falló la comunicación MCP")]
    Transport,
}

/// Vista inmutable de la acción exacta presentada por el host de confianza.
#[derive(Clone)]
pub struct ToolPreview {
    pub profile_id: String,
    pub item: CatalogItem,
    pub definition: McpServerDefinition,
    pub descriptor: ToolDescriptor,
    pub arguments: Value,
}

/// Proyección sin entradas, respuestas, comandos ni diagnósticos del servidor.
#[derive(Debug, Serialize)]
pub struct ToolAudit {
    pub id: String,
    pub profile_id: String,
    pub item_id: String,
    pub version: String,
    pub tool: String,
    pub approved: bool,
    pub state: String,
    pub started_at: u64,
    pub finished_at: Option<u64>,
}

/// Una instancia por host. El reloj y los modelos proceden del host, nunca del modelo.
/// Perfil al que se asignan los servidores que usa el agente principal en el chat. Es el
/// predefinido «rápido»: la asignación la hace la persona (nunca el agente).
pub const AGENT_PROFILE_ID: &str = PREDEFINED_FAST_ID;

/// Resuelve el secreto `(id del servidor, posición en `secret_env`)` guardado fuera de la base.
pub type SecretResolver = Arc<dyn Fn(&str, usize) -> Option<String> + Send + Sync>;

/// El perfil cuyas capacidades rigen para un agente: el suyo o, sin perfil,
/// [`AGENT_PROFILE_ID`].
pub fn capability_profile(agent_profile: &str) -> &str {
    if agent_profile.is_empty() {
        AGENT_PROFILE_ID
    } else {
        agent_profile
    }
}

/// Herramienta habilitada de un servidor asignado a un perfil.
#[derive(Debug, Clone)]
pub struct AgentTool {
    pub server: CatalogItem,
    pub descriptor: ToolDescriptor,
    /// La persona dejó «permitir siempre» para esta herramienta y el descriptor no cambió.
    pub granted: bool,
    /// El servidor es remoto (HTTP).
    pub remote: bool,
}

/// Permiso «siempre» guardado, para revisarlo y revocarlo.
#[derive(Debug, Clone, Serialize)]
pub struct ToolGrantRecord {
    pub item_id: String,
    pub server: String,
    pub tool: String,
    /// `false` si el servidor cambió la herramienta desde que se concedió: ya no rige.
    pub valid: bool,
}

pub struct ToolGateway {
    db: Arc<SqliteRepository>,
    client: McpStdio,
    http: McpHttp,
    secrets: Option<SecretResolver>,
    models: Arc<dyn Fn() -> Vec<ModelOption> + Send + Sync>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// Recupera la identidad de alta y la configuración; falla si el ítem no es ejecutable.
fn server(
    db: &Connection,
    id: &str,
) -> Result<(String, CatalogItem, McpServerDefinition), RepositoryError> {
    db.query_row("SELECT id,name,kind,version,read_only,registration,definition FROM catalog_item JOIN mcp_server ON item_id=id WHERE id=?",[id],
        |r|Ok((r.get(5)?,read_catalog_item(r)?,read_json(r,6)?))).optional().map_err(storage)?.ok_or(RepositoryError::NotFound)
}

/// Verifica titular y modelo con los datos de la transacción y la hora Unix actual.
fn current(
    db: &Connection,
    id: &str,
    models: &[ModelOption],
    now: u64,
) -> Result<bool, RepositoryError> {
    let stored = db
        .query_row(&format!("{PROFILE_SQL} WHERE id=?"), [id], read_profile)
        .optional()
        .map_err(storage)?;
    let profile = stored.or_else(|| {
        models
            .first()
            .and_then(|m| predefined_profiles(m).into_iter().find(|p| p.id == id))
    });
    Ok(profile.is_some_and(|p| validate(&p, models, now).is_ok()))
}

impl ToolGateway {
    /// Inyecta escritor único, transporte, catálogo evaluado actual y reloj en segundos Unix.
    pub fn new(
        db: Arc<SqliteRepository>,
        client: McpStdio,
        models: impl Fn() -> Vec<ModelOption> + Send + Sync + 'static,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            db,
            client,
            http: McpHttp::new(),
            secrets: None,
            models: Arc::new(models),
            clock: Arc::new(clock),
        }
    }

    /// Reemplaza el transporte HTTP (plazos propios en pruebas).
    pub fn with_http(mut self, http: McpHttp) -> Self {
        self.http = http;
        self
    }

    /// Conecta el almacén de secretos: se consulta en cada llamada para los `secret_env`.
    pub fn with_secrets(mut self, resolver: SecretResolver) -> Self {
        self.secrets = Some(resolver);
        self
    }

    /// Copia la definición con su id y los secretos resueltos para esta única llamada. Un secreto
    /// ausente no es un error acá: el servidor lo notará (típicamente, `401` o un fallo propio).
    fn resolved(&self, item_id: &str, definition: &McpServerDefinition) -> McpServerDefinition {
        let mut out = definition.clone();
        out.item = item_id.to_owned();
        if let Some(resolve) = &self.secrets {
            out.secrets = definition
                .secret_env
                .iter()
                .enumerate()
                .filter_map(|(index, name)| {
                    resolve(item_id, index).map(|value| (name.clone(), value))
                })
                .collect();
        }
        out
    }

    /// Descubre herramientas por el transporte que corresponde a la definición.
    async fn list_tools_for(
        &self,
        definition: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, TransportError> {
        if definition.is_remote() {
            self.http.list_tools(definition, cancel).await
        } else {
            self.client.list_tools(definition, cancel).await
        }
    }

    /// Llama comprobando antes el descriptor y la autorización, por el transporte que corresponde.
    async fn checked_call_for(
        &self,
        definition: &McpServerDefinition,
        descriptor: &ToolDescriptor,
        args: &Value,
        cancel: &CancellationToken,
        authorize: impl AsyncFnOnce(bool) -> bool,
    ) -> Result<ToolOutcome, TransportError> {
        if definition.is_remote() {
            self.http
                .checked_call(definition, descriptor, args, cancel, authorize)
                .await
        } else {
            self.client
                .checked_call(definition, descriptor, args, cancel, authorize)
                .await
        }
    }

    /// Registra en una transacción un ejecutable sin secretos. No lo lanza. Sus carpetas
    /// permitidas quedan abiertas en el disco desde el alta. Rechaza duplicados, rutas relativas,
    /// carpetas que no se pueden permitir ni abrir, y aislamiento donde no existe; el ítem no
    /// concede permisos de ejecución.
    pub async fn register(
        &self,
        item: CatalogItem,
        mut definition: McpServerDefinition,
    ) -> Result<(), RepositoryError> {
        validate_item(&item)?;
        self.settle(definition.sandbox.as_mut())?;
        let path = Path::new(&definition.command);
        let launchable = definition.is_remote()
            || (path.is_absolute()
                && !(cfg!(windows)
                    && !path
                        .extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("exe"))));
        if item.kind != CatalogKind::McpServer || definition.validate().is_err() || !launchable {
            return Err(RepositoryError::InvalidInput);
        }
        let (id, sandbox) = (item.id.clone(), definition.sandbox.clone());
        let mut opened = definition.clone();
        opened.item = id.clone();
        self.db.write(move |db|{
            let inserted=db.execute("INSERT INTO catalog_item(id,name,kind,version,read_only) VALUES(?,?,'mcp_server',?,?) ON CONFLICT(id) DO NOTHING",params![item.id,item.name,item.version,item.read_only]).map_err(storage)?;
            if inserted==0{return Err(RepositoryError::RequestConflict)}
            db.execute("INSERT INTO mcp_server VALUES(?,?,?)",params![item.id,Uuid::new_v4().to_string(),serde_json::to_string(&definition).map_err(storage)?]).map_err(storage)?;
            Ok(())
        }).await?;
        // Si una carpeta no se puede abrir, no queda registrado prometiendo lo que no puede usar.
        if let Some(sandbox) = sandbox
            && self.client.grant_folders(&opened, &sandbox).await.is_err()
        {
            let _ = self.remove(id).await;
            return Err(RepositoryError::InvalidInput);
        }
        Ok(())
    }

    /// Da de baja el servidor y revoca sus asignaciones; conserva el historial. Si es local,
    /// borra también su carpeta, su contenedor y el acceso que tuviera a otras.
    pub async fn remove(&self, id: String) -> Result<(), RepositoryError> {
        let key = id.clone();
        let mut definition = self
            .db
            .write(move |db| {
                let (_, _, definition) = server(db, &key)?;
                db.execute("DELETE FROM catalog_item WHERE id=?", [key])
                    .map_err(storage)?;
                Ok(definition)
            })
            .await?;
        if !definition.is_remote() {
            definition.item = id;
            self.client.forget(&definition).await;
        }
        Ok(())
    }

    /// Comprueba que las carpetas se puedan permitir, deja su ruta real y junta las repetidas: la
    /// misma carpeta por dos rutas, o pedida para leer y para escribir, queda una sola vez y vale
    /// el permiso más amplio. El alta y el cambio ya lo hacen; por separado sirve para explicarle
    /// a la persona (o al agente) que el problema es una carpeta.
    ///
    /// # Errors
    /// `InvalidInput` si alguna no se puede permitir o si este sistema no puede aislar.
    pub fn settle(&self, sandbox: Option<&mut McpSandbox>) -> Result<(), RepositoryError> {
        match sandbox {
            Some(_) if !ISOLATION_AVAILABLE => Err(RepositoryError::InvalidInput),
            Some(sandbox) => {
                self.client
                    .settle(sandbox)
                    .map_err(|_| RepositoryError::InvalidInput)?;
                let mut unique: Vec<SandboxFolder> = Vec::new();
                for folder in sandbox.folders.drain(..) {
                    match unique
                        .iter_mut()
                        .find(|seen| seen.path.to_lowercase() == folder.path.to_lowercase())
                    {
                        Some(seen) => seen.write |= folder.write,
                        None => unique.push(folder),
                    }
                }
                sandbox.folders = unique;
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Cambia el aislamiento de un servidor local; `None` es el modo de confianza. Lo que se
    /// permite queda aplicado en el disco desde ya, y lo que se quita, retirado; el modo rige
    /// desde la próxima vez que se abra. No toca herramientas ni permisos: es una decisión de la
    /// persona sobre el mismo programa.
    ///
    /// Primero retira lo que deja de estar permitido, después abre lo nuevo y al final guarda.
    /// Si algo falla, vuelve a dejar el disco como estaba y devuelve `Storage`, para no mostrar
    /// como abierta una carpeta que no lo está.
    pub async fn set_sandbox(
        &self,
        id: String,
        mut sandbox: Option<McpSandbox>,
    ) -> Result<(), RepositoryError> {
        self.settle(sandbox.as_mut())?;
        let key = id.clone();
        let (registration, _, mut definition) = self.db.read(move |db| server(db, &key)).await?;
        definition.item = id.clone();
        let old = std::mem::replace(&mut definition.sandbox, sandbox).unwrap_or_default();
        let kept = definition.sandbox.clone().unwrap_or_default();
        let dropped = old
            .folders
            .iter()
            .filter(|folder| !kept.folders.contains(folder))
            .cloned()
            .collect();
        if definition.validate().is_err() {
            return Err(RepositoryError::InvalidInput);
        }
        self.client
            .revoke_folders(&definition, dropped, definition.sandbox.is_none())
            .await
            .map_err(|error| RepositoryError::Storage(error.to_string()))?;
        let granted = self.client.grant_folders(&definition, &kept).await;
        if granted.is_err() {
            // No se pudo abrir lo nuevo: el disco vuelve a lo que la base todavía dice.
            let _ = self.client.grant_folders(&definition, &old).await;
        }
        granted.map_err(|error| RepositoryError::Storage(error.to_string()))?;
        let rollback = definition.clone();
        let written = self
            .db
            .write(move |db| {
                let changed = db
                    .execute(
                        "UPDATE mcp_server SET definition=? WHERE item_id=? AND registration=?",
                        params![
                            serde_json::to_string(&definition).map_err(storage)?,
                            id,
                            registration
                        ],
                    )
                    .map_err(storage)?;
                if changed == 0 {
                    return Err(RepositoryError::NotFound);
                }
                Ok(())
            })
            .await;
        if written.is_err() {
            // No quedó guardado: el disco vuelve a lo que la base todavía dice.
            let _ = self.client.grant_folders(&rollback, &old).await;
        }
        written
    }

    /// Descubre herramientas sin habilitarlas. Un cambio, desaparición o nueva alta
    /// invalida autorizaciones anteriores; un fallo del transporte no publica listas parciales.
    pub async fn refresh(
        &self,
        id: String,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, GatewayError> {
        let key = id.clone();
        let (registration, _, definition) = self.db.read(move |db| server(db, &key)).await?;
        let tools = self
            .list_tools_for(&self.resolved(&id, &definition), cancel)
            .await
            .map_err(transport)?;
        // Las indicaciones son un extra: si no llegan, las herramientas valen igual.
        let resolved = self.resolved(&id, &definition);
        let info = if definition.is_remote() {
            self.http.info(&resolved, cancel).await
        } else {
            self.client.info(&resolved, cancel).await
        };
        let instructions = info.ok().and_then(|info| info.instructions);
        self.db
            .write(move |db| {
                if server(db, &id)?.0 != registration {
                    return Err(RepositoryError::RequestConflict);
                }
                let mut stmt = db
                    .prepare("SELECT name FROM mcp_tool WHERE item_id=?")
                    .map_err(storage)?;
                let old = stmt
                    .query_map([&id], |r| r.get::<_, String>(0))
                    .map_err(storage)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(storage)?;
                for name in old {
                    if !tools.iter().any(|t| t.name == name) {
                        db.execute(
                            "DELETE FROM mcp_tool WHERE item_id=? AND name=?",
                            params![id, name],
                        )
                        .map_err(storage)?;
                    }
                }
                for tool in &tools {
                    db.execute(
                        "INSERT INTO mcp_tool(item_id,name,descriptor) VALUES(?,?,?)
                    ON CONFLICT(item_id,name) DO UPDATE SET descriptor=excluded.descriptor,enabled=0
                    WHERE descriptor<>excluded.descriptor",
                        params![id, tool.name, serde_json::to_string(tool).map_err(storage)?],
                    )
                    .map_err(storage)?;
                }
                db.execute("DELETE FROM mcp_server_info WHERE item_id=?", [&id])
                    .map_err(storage)?;
                if let Some(text) = &instructions {
                    db.execute(
                        "INSERT INTO mcp_server_info(item_id,instructions) VALUES(?,?)",
                        params![id, text],
                    )
                    .map_err(storage)?;
                }
                Ok(tools)
            })
            .await
            .map_err(Into::into)
    }

    /// Lee las configuraciones locales sin iniciar procesos. Solo para el panel de administración.
    pub async fn servers(
        &self,
    ) -> Result<Vec<(CatalogItem, McpServerDefinition)>, RepositoryError> {
        self.db
            .read(|db| {
                db.prepare(
                    "SELECT id,name,kind,version,read_only,definition FROM catalog_item
                        JOIN mcp_server ON item_id=id ORDER BY name,id",
                )
                .map_err(storage)?
                .query_map([], |r| Ok((read_catalog_item(r)?, read_json(r, 5)?)))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await
    }

    /// Lista el último descubrimiento persistido sin iniciar procesos. Falla si el servidor se eliminó.
    pub async fn tools(&self, id: String) -> Result<Vec<(ToolDescriptor, bool)>, RepositoryError> {
        self.db
            .read(move |db| {
                server(db, &id)?;
                db.prepare("SELECT descriptor,enabled FROM mcp_tool WHERE item_id=? ORDER BY name")
                    .map_err(storage)?
                    .query_map([id], |r| Ok((read_json(r, 0)?, r.get(1)?)))
                    .map_err(storage)?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(storage)
            })
            .await
    }

    /// Habilita únicamente el descriptor visto; rechaza una vista obsoleta o desconocida.
    pub async fn set_enabled(
        &self,
        id: String,
        tool: ToolDescriptor,
        enabled: bool,
    ) -> Result<(), RepositoryError> {
        self.db
            .write(move |db| {
                let count = db
                    .execute(
                        "UPDATE mcp_tool SET enabled=? WHERE item_id=? AND name=? AND descriptor=?",
                        params![
                            enabled,
                            id,
                            tool.name,
                            serde_json::to_string(&tool).map_err(storage)?
                        ],
                    )
                    .map_err(storage)?;
                if count == 0 {
                    return Err(RepositoryError::NotFound);
                }
                Ok(())
            })
            .await
    }

    /// Herramientas habilitadas de los servidores asignados a `profile`
    /// ([`capability_profile`]), con si ya tienen el permiso «siempre» vigente. No inicia procesos.
    pub async fn agent_tools(&self, profile: &str) -> Result<Vec<AgentTool>, RepositoryError> {
        let profile = profile.to_owned();
        self.db
            .read(move |db| {
                db.prepare(
                    "SELECT c.id,c.name,c.kind,c.version,c.read_only,t.descriptor,
                            EXISTS(SELECT 1 FROM mcp_grant g WHERE g.item_id=t.item_id
                                   AND g.tool=t.name AND g.descriptor=t.descriptor),s.definition
                     FROM catalog_item c JOIN mcp_server s ON s.item_id=c.id
                     JOIN mcp_tool t ON t.item_id=c.id
                     JOIN catalog_assignment a ON a.item_id=c.id AND a.profile_id=?
                     WHERE t.enabled=1 ORDER BY c.name,c.id,t.name",
                )
                .map_err(storage)?
                .query_map([&profile], |r| {
                    let definition: McpServerDefinition = read_json(r, 7)?;
                    Ok(AgentTool {
                        server: read_catalog_item(r)?,
                        descriptor: read_json(r, 5)?,
                        granted: r.get(6)?,
                        remote: definition.is_remote(),
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await
    }

    /// Ids de los servidores asignados a `profile`.
    pub async fn assigned_servers(&self, profile: &str) -> Result<Vec<String>, RepositoryError> {
        let profile = profile.to_owned();
        self.db
            .read(move |db| {
                db.prepare(
                    "SELECT item_id FROM catalog_assignment WHERE profile_id=?
                     AND item_id IN (SELECT item_id FROM mcp_server)",
                )
                .map_err(storage)?
                .query_map([&profile], |r| r.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await
    }

    /// Deja «permitir siempre» para una herramienta habilitada, atado al descriptor actual.
    /// `NotFound` si la herramienta no existe o no está habilitada; `InvalidInput` si envía o
    /// invita a terceros ([`crate::sends_to_others`]).
    pub async fn grant_tool(&self, item: String, tool: String) -> Result<(), RepositoryError> {
        if crate::sends_to_others(&tool) {
            return Err(RepositoryError::InvalidInput);
        }
        let now = (self.clock)();
        self.db
            .write(move |db| {
                let count = db
                    .execute(
                        "INSERT OR REPLACE INTO mcp_grant(item_id,tool,descriptor,granted_at)
                         SELECT item_id,name,descriptor,? FROM mcp_tool
                         WHERE item_id=? AND name=? AND enabled=1",
                        params![now, item, tool],
                    )
                    .map_err(storage)?;
                if count == 0 {
                    return Err(RepositoryError::NotFound);
                }
                Ok(())
            })
            .await
    }

    /// Retira el permiso «siempre» de una herramienta; no falla si no existía.
    pub async fn revoke_grant(&self, item: String, tool: String) -> Result<(), RepositoryError> {
        self.db
            .write(move |db| {
                db.execute(
                    "DELETE FROM mcp_grant WHERE item_id=? AND tool=?",
                    params![item, tool],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await
    }

    /// Todos los permisos «siempre» guardados, con si siguen vigentes.
    pub async fn grants(&self) -> Result<Vec<ToolGrantRecord>, RepositoryError> {
        self.db
            .read(|db| {
                db.prepare(
                    "SELECT g.item_id,c.name,g.tool,
                            EXISTS(SELECT 1 FROM mcp_tool t WHERE t.item_id=g.item_id
                                   AND t.name=g.tool AND t.descriptor=g.descriptor AND t.enabled=1)
                     FROM mcp_grant g JOIN catalog_item c ON c.id=g.item_id ORDER BY c.name,g.tool",
                )
                .map_err(storage)?
                .query_map([], |r| {
                    Ok(ToolGrantRecord {
                        item_id: r.get(0)?,
                        server: r.get(1)?,
                        tool: r.get(2)?,
                        valid: r.get(3)?,
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await
    }

    /// Ejecuta una herramienta por pedido de un agente con el perfil `profile`, después de que la persona la
    /// aprobó en el chat (o la dejó en «siempre»). No pasa por el perfil con modelo evaluado:
    /// el chat usa su propio proveedor. Sí exige, en el momento de la llamada y de nuevo justo
    /// antes de enviar los argumentos, que el servidor siga asignado a ese perfil, que
    /// la herramienta siga habilitada y con el mismo descriptor, y, si `require_grant`, que el
    /// permiso «siempre» siga vigente. Revocar cualquiera de ellos mientras corre la corta.
    /// Deja un registro en la auditoría (`tool_call`) con el perfil del agente.
    ///
    /// # Errores
    /// `Denied` si algo de lo anterior falla; `Cancelled`; `Transport`; `Store`.
    pub async fn agent_call(
        &self,
        profile: &str,
        item: String,
        tool: String,
        args: Value,
        cancel: &CancellationToken,
        require_grant: bool,
    ) -> Result<ToolOutcome, GatewayError> {
        if !is_item_id(&item)
            || !is_tool_name(&tool)
            || !args.is_object()
            || serde_json::to_vec(&args).map_err(storage)?.len() > 65536
        {
            return Err(RepositoryError::InvalidInput.into());
        }
        let id = Uuid::new_v4().to_string();
        let now = (self.clock)();
        let profile = profile.to_owned();
        let (key, item_key, tool_key) = (id.clone(), item.clone(), tool.clone());
        let holder = profile.clone();
        // Enviar solo corre con una aprobación recién dada, nunca con un permiso guardado.
        let sends = crate::sends_to_others(&tool);
        let prepared = self
            .db
            .write(move |db| {
                let found: Option<(ToolDescriptor, bool)> = db
                    .query_row(
                        "SELECT t.descriptor,
                                EXISTS(SELECT 1 FROM mcp_grant g WHERE g.item_id=t.item_id
                                       AND g.tool=t.name AND g.descriptor=t.descriptor)
                         FROM mcp_tool t JOIN catalog_assignment a ON a.item_id=t.item_id
                         WHERE a.profile_id=? AND t.item_id=? AND t.name=? AND t.enabled=1",
                        params![holder, item_key, tool_key],
                        |r| Ok((read_json(r, 0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(storage)?;
                let allowed = found.as_ref().is_some_and(|(_, granted)| (*granted && !sends) || !require_grant);
                db.execute(
                    "INSERT INTO tool_call(id,profile_id,item_id,version,tool,approved,state,started_at,finished_at)
                     VALUES(?,?,?,coalesce((SELECT version FROM catalog_item WHERE id=?),''),?,?,?,?,?)",
                    params![
                        key,
                        holder,
                        item_key,
                        item_key,
                        tool_key,
                        allowed,
                        if allowed { "running" } else { "denied" },
                        now,
                        (!allowed).then_some(now)
                    ],
                )
                .map_err(storage)?;
                match found.filter(|_| allowed) {
                    Some((descriptor, _)) => {
                        let (_, _, definition) = server(db, &item_key)?;
                        Ok(Some((definition, descriptor)))
                    }
                    None => Ok(None),
                }
            })
            .await?;
        let (definition, descriptor) = prepared.ok_or(GatewayError::Denied)?;
        let definition = self.resolved(&item, &definition);
        let still_allowed = async || -> bool {
            let (call, item, tool) = (id.clone(), item.clone(), tool.clone());
            let profile = profile.clone();
            self.db
                .read(move |db| {
                    db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM tool_call c WHERE c.id=?1 AND c.state='running')
                            AND EXISTS(SELECT 1 FROM mcp_tool t JOIN catalog_assignment a ON a.item_id=t.item_id
                                       WHERE a.profile_id=?2 AND t.item_id=?3 AND t.name=?4 AND t.enabled=1)
                            AND (?5=0 OR EXISTS(SELECT 1 FROM mcp_grant g JOIN mcp_tool t ON t.item_id=g.item_id AND t.name=g.tool
                                       WHERE g.item_id=?3 AND g.tool=?4 AND g.descriptor=t.descriptor))",
                        params![call, profile, item, tool, require_grant],
                        |r| r.get(0),
                    )
                    .map_err(storage)
                })
                .await
                .unwrap_or(false)
        };
        let operation =
            self.checked_call_for(&definition, &descriptor, &args, cancel, async |matches| {
                matches && still_allowed().await
            });
        tokio::pin!(operation);
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let result = loop {
            tokio::select! {biased;
                _ = cancel.cancelled() => break Err(GatewayError::Cancelled),
                result = &mut operation => break result.map_err(transport),
                _ = tick.tick() => if !still_allowed().await { break Err(GatewayError::Denied) },
            }
        };
        let state = match &result {
            Ok(out) if out.is_error => "tool_error",
            Ok(_) => "succeeded",
            Err(GatewayError::Cancelled) => "cancelled",
            Err(GatewayError::Denied) => "revoked",
            Err(_) => "failed",
        };
        let (call, finished) = (id.clone(), (self.clock)());
        self.db
            .write(move |db| {
                db.execute(
                    "UPDATE tool_call SET state=?,finished_at=? WHERE id=? AND state='running'",
                    params![state, finished, call],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await?;
        result
    }

    /// Lee el recurso `uri` de un servidor **asignado a `profile`**. Los
    /// permisos «siempre» son por herramienta, así que acá la autorización es la
    /// asignación; quien llama debe haber comprobado además que la persona aprobó
    /// esa URI concreta. Revocar la asignación corta la lectura en curso, y cada
    /// intento queda en la auditoría como `resources/read`.
    ///
    /// # Errores
    /// `Store(InvalidInput)` si el id o la URI no sirven; `Denied` si el servidor
    /// no está asignado; los de transporte y cancelación.
    pub async fn read_resource(
        &self,
        profile: &str,
        item: String,
        uri: String,
        cancel: &CancellationToken,
    ) -> Result<ToolOutcome, GatewayError> {
        if !is_item_id(&item)
            || uri.is_empty()
            || uri.len() > 2048
            || uri.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(RepositoryError::InvalidInput.into());
        }
        let id = Uuid::new_v4().to_string();
        let now = (self.clock)();
        let (key, item_key) = (id.clone(), item.clone());
        let profile = profile.to_owned();
        let definition = self
            .db
            .write(move |db| {
                let allowed: bool = db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM catalog_assignment a
                             JOIN mcp_server s ON s.item_id=a.item_id
                             WHERE a.profile_id=? AND a.item_id=?)",
                        params![profile, item_key],
                        |r| r.get(0),
                    )
                    .map_err(storage)?;
                db.execute(
                    "INSERT INTO tool_call(id,profile_id,item_id,version,tool,approved,state,started_at,finished_at)
                     VALUES(?,?,?,coalesce((SELECT version FROM catalog_item WHERE id=?),''),'resources/read',?,?,?,?)",
                    params![
                        key,
                        profile,
                        item_key,
                        item_key,
                        allowed,
                        if allowed { "running" } else { "denied" },
                        now,
                        (!allowed).then_some(now)
                    ],
                )
                .map_err(storage)?;
                if !allowed {
                    return Ok(None);
                }
                let (_, _, definition) = server(db, &item_key)?;
                Ok(Some(definition))
            })
            .await?
            .ok_or(GatewayError::Denied)?;
        let definition = self.resolved(&item, &definition);
        let still_allowed = async || -> bool {
            let call = id.clone();
            self.db
                .read(move |db| {
                    db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM tool_call WHERE id=? AND state='running')",
                        [call],
                        |r| r.get(0),
                    )
                    .map_err(storage)
                })
                .await
                .unwrap_or(false)
        };
        let operation = async {
            if definition.is_remote() {
                self.http
                    .checked_read(&definition, &uri, cancel, still_allowed)
                    .await
            } else {
                self.client
                    .checked_read(&definition, &uri, cancel, still_allowed)
                    .await
            }
        };
        tokio::pin!(operation);
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let result = loop {
            tokio::select! {biased;
                _ = cancel.cancelled() => break Err(GatewayError::Cancelled),
                result = &mut operation => break result.map_err(transport),
                _ = tick.tick() => if !still_allowed().await { break Err(GatewayError::Denied) },
            }
        };
        let state = match &result {
            Ok(_) => "succeeded",
            Err(GatewayError::Cancelled) => "cancelled",
            Err(GatewayError::Denied) => "revoked",
            Err(_) => "failed",
        };
        let (call, finished) = (id.clone(), (self.clock)());
        self.db
            .write(move |db| {
                db.execute(
                    "UPDATE tool_call SET state=?,finished_at=? WHERE id=? AND state='running'",
                    params![state, finished, call],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await?;
        result
    }

    /// Indicaciones que el servidor escribió sobre sí mismo al descubrirlo. Texto externo.
    pub async fn instructions(&self, item: String) -> Result<Option<String>, RepositoryError> {
        self.db
            .read(move |db| {
                db.query_row(
                    "SELECT instructions FROM mcp_server_info WHERE item_id=?",
                    [item],
                    |r| r.get(0),
                )
                .optional()
                .map_err(storage)
            })
            .await
    }

    async fn skill_request(
        &self,
        profile: &str,
        item: &str,
        method: &str,
        params: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, GatewayError> {
        if !self
            .assigned_servers(profile)
            .await?
            .iter()
            .any(|id| id == item)
        {
            return Err(GatewayError::Denied);
        }
        let key = item.to_owned();
        let (_, _, definition) = self.db.read(move |db| server(db, &key)).await?;
        let definition = self.resolved(item, &definition);
        if definition.is_remote() {
            self.http
                .skill_request(&definition, method, params, cancel)
                .await
        } else {
            self.client
                .skill_request(&definition, method, params, cancel)
                .await
        }
        .map_err(transport)
    }

    /// Skills que el servidor anuncia, sin descargar ningún archivo. Las entradas que no
    /// cumplen la especificación se omiten.
    ///
    /// # Errores
    /// `Denied` si el servidor no está asignado al agente; `Transport` si no publica skills.
    pub async fn skills(
        &self,
        profile: &str,
        item: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<SkillEntry>, GatewayError> {
        let mut found = Vec::new();
        let mut params = serde_json::json!({});
        for _ in 0..16 {
            let page = self
                .skill_request(profile, item, "skills/list", params, cancel)
                .await?;
            found.extend(
                page["skills"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| SkillEntry::parse(entry).ok()),
            );
            match page["nextCursor"].as_str() {
                Some(cursor) if !cursor.is_empty() => {
                    params = serde_json::json!({"cursor": cursor});
                }
                _ => break,
            }
        }
        Ok(found)
    }

    /// La entrada vigente de una skill, aunque no figure en la lista.
    pub async fn skill(
        &self,
        profile: &str,
        item: &str,
        uri: &str,
        cancel: &CancellationToken,
    ) -> Result<SkillEntry, GatewayError> {
        let reply = self
            .skill_request(
                profile,
                item,
                "skills/get",
                serde_json::json!({"uri": uri}),
                cancel,
            )
            .await?;
        SkillEntry::parse(&reply["skill"])
            .ok()
            .filter(|entry| entry.uri == uri)
            .ok_or(GatewayError::Transport)
    }

    /// Guarda la aprobación de la persona para este manifiesto exacto.
    pub async fn approve_skill(
        &self,
        item: String,
        uri: String,
        manifest: String,
    ) -> Result<(), RepositoryError> {
        let now = (self.clock)();
        self.db
            .write(move |db| {
                server(db, &item)?;
                db.execute(
                    "INSERT INTO mcp_skill_grant(item_id,uri,manifest,granted_at) VALUES(?,?,?,?)
                     ON CONFLICT(item_id,uri) DO UPDATE SET manifest=excluded.manifest,granted_at=excluded.granted_at",
                    params![item, uri, manifest, now],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await
    }

    /// Skills de servidores que la persona aprobó: id del servidor, su nombre y la uri.
    pub async fn approved_skills(&self) -> Result<Vec<(String, String, String)>, RepositoryError> {
        self.db
            .read(|db| {
                db.prepare(
                    "SELECT g.item_id,c.name,g.uri FROM mcp_skill_grant g
                     JOIN catalog_item c ON c.id=g.item_id ORDER BY c.name,g.uri",
                )
                .map_err(storage)?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await
    }

    /// Olvida la aprobación de una skill: la próxima vez se pide de nuevo. No falla si no estaba.
    pub async fn revoke_skill(&self, item: String, uri: String) -> Result<(), RepositoryError> {
        self.db
            .write(move |db| {
                db.execute(
                    "DELETE FROM mcp_skill_grant WHERE item_id=? AND uri=?",
                    params![item, uri],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await
    }

    /// `true` si la persona aprobó exactamente el manifiesto de `entry` en ese servidor.
    pub async fn skill_approved(
        &self,
        item: &str,
        entry: &SkillEntry,
    ) -> Result<bool, RepositoryError> {
        let (item, uri, manifest) = (item.to_owned(), entry.uri.clone(), entry.manifest());
        self.db
            .read(move |db| {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM mcp_skill_grant WHERE item_id=? AND uri=? AND manifest=?)",
                    params![item, uri, manifest],
                    |r| r.get(0),
                )
                .map_err(storage)
            })
            .await
    }

    /// Lee un archivo de una skill y lo entrega solo si coincide con el manifiesto. Con
    /// `require_approval` en `false` el llamador ya tiene el permiso de la persona para `entry`.
    /// `reference` es una ruta relativa a la skill; `None` es el `SKILL.md`.
    ///
    /// # Errores
    /// `Denied` si no está aprobada tal como está, si el archivo no es parte de ella, o el
    /// servidor no está asignado; `Transport` si el contenido no coincide.
    pub async fn read_skill(
        &self,
        profile: &str,
        item: &str,
        entry: &SkillEntry,
        reference: Option<&str>,
        require_approval: bool,
        cancel: &CancellationToken,
    ) -> Result<String, GatewayError> {
        if require_approval && !self.skill_approved(item, entry).await? {
            return Err(GatewayError::Denied);
        }
        let file = entry.file(reference).map_err(|_| GatewayError::Denied)?;
        let reply = self
            .skill_request(
                profile,
                item,
                "resources/read",
                serde_json::json!({"uri": file.uri}),
                cancel,
            )
            .await?;
        let content = &reply["contents"][0];
        let bytes = match (content["text"].as_str(), content["blob"].as_str()) {
            (Some(text), _) => text.as_bytes().to_vec(),
            (None, Some(blob)) => STANDARD.decode(blob).map_err(|_| GatewayError::Transport)?,
            _ => return Err(GatewayError::Transport),
        };
        entry
            .verify(file, &bytes)
            .map_err(|_| GatewayError::Transport)
    }

    /// Devuelve las últimas decisiones, como máximo 500, incluso tras eliminar el servidor.
    pub async fn audit(&self, limit: usize) -> Result<Vec<ToolAudit>, RepositoryError> {
        self.db.read(move |db|{
            db.prepare("SELECT id,profile_id,item_id,version,tool,approved,state,started_at,finished_at
                        FROM tool_call ORDER BY rowid DESC LIMIT ?").map_err(storage)?
                .query_map([limit.min(500)],|r|Ok(ToolAudit{
                    id:r.get(0)?,profile_id:r.get(1)?,item_id:r.get(2)?,version:r.get(3)?,
                    tool:r.get(4)?,approved:r.get(5)?,state:r.get(6)?,started_at:r.get(7)?,
                    finished_at:r.get(8)?
                })).map_err(storage)?
                .collect::<rusqlite::Result<_>>().map_err(storage)
        }).await
    }

    /// Valida la vigencia y aplica una transición solo mientras la solicitud siga activa.
    /// Los disparadores invalidan cambios de asignación, titular o herramienta aun entre lecturas.
    async fn transition(&self, id: &str, state: &'static str) -> Result<(), GatewayError> {
        let id = id.to_owned();
        let models = (self.models)();
        let clock = self.clock.clone();
        let allowed=self.db.write(move |db|{
            let profile:Option<String>=db.query_row(
                "SELECT profile_id FROM tool_call WHERE id=? AND state IN ('pending','running')",
                [&id],|r|r.get(0)
            ).optional().map_err(storage)?;
            let Some(profile)=profile else{return Ok(false)};
            let now=clock();
            let active=current(db,&profile,&models,now)?;
            let next=if active{state}else{"revoked"};
            if !next.is_empty(){
                db.execute("UPDATE tool_call SET state=?,approved=approved OR ?,finished_at=? WHERE id=?",
                    params![next,next=="running",(next!="running").then_some(now),id]
                ).map_err(storage)?;
            }
            Ok(active)
        }).await?;
        if allowed {
            Ok(())
        } else {
            Err(GatewayError::Denied)
        }
    }

    /// Ejecuta una única acción manual tras confirmación del host. Los argumentos
    /// son un objeto JSON de hasta 64 KiB. Ningún fallo se reintenta automáticamente.
    /// La cancelación corta el hijo directo; no deshace efectos ya realizados.
    pub async fn invoke(
        &self,
        profile: String,
        item: String,
        tool: String,
        args: Value,
        cancel: &CancellationToken,
        confirm: impl AsyncFnOnce(ToolPreview) -> bool,
    ) -> Result<ToolOutcome, GatewayError> {
        if !is_profile_id(&profile)
            || !is_item_id(&item)
            || !is_tool_name(&tool)
            || !args.is_object()
            || serde_json::to_vec(&args).map_err(storage)?.len() > 65536
        {
            return Err(RepositoryError::InvalidInput.into());
        }
        let id = Uuid::new_v4().to_string();
        let key = id.clone();
        let models = (self.models)();
        let clock = self.clock.clone();
        let preview=self.db.write(move |db|{
            let now=clock();
            let descriptor:Option<ToolDescriptor>=db.query_row(
                "SELECT descriptor FROM mcp_tool JOIN catalog_assignment USING(item_id)
                 WHERE profile_id=? AND item_id=? AND name=? AND enabled=1",
                params![profile,item,tool],|r|read_json(r,0)
            ).optional().map_err(storage)?;
            let allowed=descriptor.is_some()&&current(db,&profile,&models,now)?;
            db.execute("INSERT INTO tool_call(id,profile_id,item_id,version,tool,state,started_at,finished_at)
                        VALUES(?,?,?,coalesce((SELECT version FROM catalog_item WHERE id=?),''),?,?,?,?)",
                params![key,profile,item,item,tool,if allowed{"pending"}else{"denied"},now,(!allowed).then_some(now)]).map_err(storage)?;
            if let Some(descriptor)=descriptor.filter(|_|allowed){
                let (_,item,definition)=server(db,&item)?;
                Ok(Some(ToolPreview{profile_id:profile,item,definition,descriptor,arguments:args}))
            }else{Ok(None)}
        }).await?.ok_or(GatewayError::Denied)?;
        let operation = async {
            if !confirm(preview.clone()).await {
                return Err(GatewayError::Declined);
            }
            self.transition(&id, "running").await?;
            let result = self
                .checked_call_for(
                    &self.resolved(&preview.item.id, &preview.definition),
                    &preview.descriptor,
                    &preview.arguments,
                    cancel,
                    async |matches| {
                        if !matches {
                            let _ = self
                                .set_enabled(
                                    preview.item.id.clone(),
                                    preview.descriptor.clone(),
                                    false,
                                )
                                .await;
                            return false;
                        }
                        self.transition(&id, "").await.is_ok()
                    },
                )
                .await;
            result.map_err(transport)
        };
        tokio::pin!(operation);
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let result = loop {
            tokio::select! {biased;
                _=cancel.cancelled()=>break Err(GatewayError::Cancelled),
                result=&mut operation=>break result,
                _=tick.tick()=>self.transition(&id,"").await?,
            }
        };
        let state = match &result {
            Ok(out) if out.is_error => "tool_error",
            Ok(_) => "succeeded",
            Err(GatewayError::Declined) => "declined",
            Err(GatewayError::Cancelled) => "cancelled",
            Err(_) => "failed",
        };
        self.transition(&id, state).await?;
        result
    }
}

/// Evita que mensajes remotos o rutas del ejecutable atraviesen la pasarela.
fn transport(error: TransportError) -> GatewayError {
    match error {
        TransportError::Cancelled => GatewayError::Cancelled,
        TransportError::SignIn(_) => GatewayError::SignIn,
        _ => GatewayError::Transport,
    }
}

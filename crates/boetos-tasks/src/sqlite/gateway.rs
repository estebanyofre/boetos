//! Pasarela de servidores locales de confianza. No ofrece aislamiento por ruta.
use super::*;
use crate::{
    CatalogKind, McpServerDefinition, McpStdio, ToolDescriptor, ToolOutcome, ToolTransport,
    TransportError, is_item_id, is_profile_id, is_tool_name, predefined_profiles,
};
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
pub struct ToolGateway {
    db: Arc<SqliteRepository>,
    client: McpStdio,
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
            models: Arc::new(models),
            clock: Arc::new(clock),
        }
    }

    /// Registra en una transacción un ejecutable de confianza sin secretos. No lo lanza.
    /// Rechaza duplicados y rutas relativas; el ítem no concede permisos de ejecución.
    pub async fn register(
        &self,
        item: CatalogItem,
        definition: McpServerDefinition,
    ) -> Result<(), RepositoryError> {
        validate_item(&item)?;
        let path = Path::new(&definition.command);
        if item.kind != CatalogKind::McpServer
            || definition.validate().is_err()
            || !path.is_absolute()
            || (cfg!(windows)
                && !path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        {
            return Err(RepositoryError::InvalidInput);
        }
        self.db.write(move |db|{
            let inserted=db.execute("INSERT INTO catalog_item(id,name,kind,version,read_only) VALUES(?,?,'mcp_server',?,?) ON CONFLICT(id) DO NOTHING",params![item.id,item.name,item.version,item.read_only]).map_err(storage)?;
            if inserted==0{return Err(RepositoryError::RequestConflict)}
            db.execute("INSERT INTO mcp_server VALUES(?,?,?)",params![item.id,Uuid::new_v4().to_string(),serde_json::to_string(&definition).map_err(storage)?]).map_err(storage)?;
            Ok(())
        }).await
    }

    /// Da de baja el servidor y revoca sus asignaciones; conserva el historial.
    pub async fn remove(&self, id: String) -> Result<(), RepositoryError> {
        self.db
            .write(move |db| {
                server(db, &id)?;
                db.execute("DELETE FROM catalog_item WHERE id=?", [id])
                    .map_err(storage)?;
                Ok(())
            })
            .await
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
            .client
            .list_tools(&definition, cancel)
            .await
            .map_err(transport)?;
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
                .client
                .checked_call(
                    &preview.definition,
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
        _ => GatewayError::Transport,
    }
}

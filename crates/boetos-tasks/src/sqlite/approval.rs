//! Niveles de aprobación y permisos «siempre» de las acciones que no son MCP.
use super::*;
use crate::ApprovalLevel;

/// Permiso «siempre» de una acción, para revisarlo y revocarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionGrant {
    pub key: String,
    pub label: String,
}

/// Lee un nivel guardado. Un valor ilegible cuenta como el más estricto.
pub(super) fn read_level(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<ApprovalLevel> {
    Ok(ApprovalLevel::parse(&row.get::<_, String>(index)?).unwrap_or(ApprovalLevel::Manual))
}

impl SqliteRepository {
    async fn level(
        &self,
        sql: &'static str,
        id: Option<String>,
    ) -> Result<ApprovalLevel, RepositoryError> {
        self.read(move |db| {
            db.query_row(sql, rusqlite::params_from_iter(id), |r| read_level(r, 0))
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)
        })
        .await
    }

    /// Nivel de los chats y automatizaciones nuevos.
    pub async fn default_approval(&self) -> Result<ApprovalLevel, RepositoryError> {
        self.level("SELECT level FROM approval_default", None).await
    }

    /// Cambia el nivel de los chats nuevos; los que ya existen conservan el suyo.
    pub async fn set_default_approval(&self, level: ApprovalLevel) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute("UPDATE approval_default SET level=?", [level.as_str()])
                .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Nivel vigente de un chat; `NotFound` si ya no existe.
    pub async fn conversation_approval(
        &self,
        id: String,
    ) -> Result<ApprovalLevel, RepositoryError> {
        self.level("SELECT approval FROM conversation WHERE id=?", Some(id))
            .await
    }

    /// Nivel vigente de una ejecución: el de su chat o, sin chat, el que traía al crearse.
    pub async fn run_approval(&self, id: String) -> Result<ApprovalLevel, RepositoryError> {
        self.level(
            "SELECT coalesce(c.approval,r.approval) FROM agent_run r
             LEFT JOIN conversation c ON c.id=r.conversation_id WHERE r.id=?",
            Some(id),
        )
        .await
    }

    /// Liga una ejecución sin chat al chat donde deja sus tarjetas.
    pub async fn set_run_conversation(
        &self,
        run_id: String,
        conversation_id: String,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET conversation_id=? WHERE id=?",
                params![conversation_id, run_id],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// `true` si la persona dejó «permitir siempre» para `key`.
    pub async fn action_granted(&self, key: String) -> Result<bool, RepositoryError> {
        self.read(move |db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM action_grant WHERE key=?)",
                [key],
                |r| r.get(0),
            )
            .map_err(storage)
        })
        .await
    }

    /// Guarda «permitir siempre». Solo por una decisión de la persona.
    pub async fn grant_action(&self, grant: ActionGrant, now: u64) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "INSERT OR REPLACE INTO action_grant(key,label,granted_at) VALUES(?,?,?)",
                params![grant.key, grant.label, now],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Retira un permiso «siempre»; no falla si no existía.
    pub async fn revoke_action_grant(&self, key: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute("DELETE FROM action_grant WHERE key=?", [key])
                .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Permisos «siempre» de acciones, por nombre.
    pub async fn action_grants(&self) -> Result<Vec<ActionGrant>, RepositoryError> {
        self.read(|db| {
            db.prepare("SELECT key,label FROM action_grant ORDER BY label,key")
                .map_err(storage)?
                .query_map([], |r| {
                    Ok(ActionGrant {
                        key: r.get(0)?,
                        label: r.get(1)?,
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Deja que un workflow use estas herramientas `(servidor, herramienta)` habilitadas, y
    /// ninguna otra que tuviera permitida antes por esta vía.
    pub async fn grant_workflow_tools(
        &self,
        workflow_id: String,
        tools: Vec<(String, String)>,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "DELETE FROM workflow_tool_grant WHERE workflow_id=?",
                [&workflow_id],
            )
            .map_err(storage)?;
            for (item, tool) in tools {
                db.execute(
                    "INSERT INTO workflow_tool_grant(workflow_id,item_id,tool,descriptor)
                     SELECT ?,item_id,name,descriptor FROM mcp_tool
                     WHERE item_id=? AND name=? AND enabled=1",
                    params![workflow_id, item, tool],
                )
                .map_err(storage)?;
            }
            Ok(())
        })
        .await
    }

    /// Herramientas `(servidor, herramienta)` que un workflow puede usar y no cambiaron.
    pub async fn workflow_tools(
        &self,
        workflow_id: String,
    ) -> Result<Vec<(String, String)>, RepositoryError> {
        self.read(move |db| {
            db.prepare(
                "SELECT g.item_id,g.tool FROM workflow_tool_grant g
                 JOIN mcp_tool t ON t.item_id=g.item_id AND t.name=g.tool
                 WHERE g.workflow_id=? AND t.enabled=1 AND t.descriptor=g.descriptor",
            )
            .map_err(storage)?
            .query_map([workflow_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// `true` si el workflow de esa ejecución puede usar la herramienta y su descriptor no
    /// cambió desde que se activó.
    pub async fn workflow_tool_granted(
        &self,
        run_id: String,
        item: String,
        tool: String,
    ) -> Result<bool, RepositoryError> {
        self.read(move |db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_tool_grant g
                    JOIN mcp_tool t ON t.item_id=g.item_id AND t.name=g.tool
                    JOIN workflow_run w ON w.workflow_id=g.workflow_id
                    WHERE w.id=? AND g.item_id=? AND g.tool=?
                      AND t.enabled=1 AND t.descriptor=g.descriptor)",
                params![run_id, item, tool],
                |r| r.get(0),
            )
            .map_err(storage)
        })
        .await
    }
}

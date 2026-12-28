//! Permisos de las herramientas MCP de un workflow (TK #67 y #94).
//!
//! Un workflow corre solo, así que cada herramienta de `permissions.mcp` se
//! permite al activarlo, y solo para él: no le da «siempre» al agente. Cuenta
//! también lo que usan sus sub-workflows, porque corren dentro de la misma
//! ejecución.

use std::collections::HashMap;

use boetos_tasks::{AGENT_PROFILE_ID, AgentTool, SqliteRepository, ToolGateway, sends_to_others};
use boetos_workflows::{Workflow, WorkflowLookup, WorkflowStore, split_kind, with_sub_workflows};

/// Sub-workflows ya cargados (el análisis es síncrono).
pub struct SubWorkflows(HashMap<String, Workflow>);

impl WorkflowLookup for SubWorkflows {
    fn find(&self, id: &str) -> Option<Workflow> {
        self.0.get(id).cloned()
    }
}

/// Carga los sub-workflows que `def` llama, a cualquier profundidad. Omite los que no existen.
pub async fn sub_workflows(db: &SqliteRepository, def: &Workflow) -> SubWorkflows {
    fn targets(def: &Workflow) -> impl Iterator<Item = String> {
        def.nodes
            .iter()
            .filter(|node| {
                split_kind(&node.kind).is_some_and(|(name, _)| name == "flow.sub_workflow")
            })
            .filter_map(|node| node.params["workflow"].as_str().map(str::to_owned))
    }
    let mut found = HashMap::new();
    let mut pending: Vec<String> = targets(def).collect();
    while let Some(id) = pending.pop() {
        if !found.contains_key(&id)
            && let Ok(Some(record)) = WorkflowStore::get(db, &id).await
        {
            pending.extend(targets(&record.definition));
            found.insert(id, record.definition);
        }
    }
    SubWorkflows(found)
}

/// `def` con todo lo que hacen sus sub-workflows: es lo que se aprueba al aprobarlo.
pub async fn whole(db: &SqliteRepository, def: &Workflow) -> Workflow {
    with_sub_workflows(def, &sub_workflows(db, def).await)
}

/// Estado de los permisos de las herramientas que declara un workflow.
#[derive(Debug, Default, PartialEq)]
pub struct Grants {
    /// Las que puede usar al activarse: `(id del servidor, herramienta)`.
    tools: Vec<(String, String)>,
    /// Etiquetas de las que todavía no tenían permiso.
    pub missing: Vec<String>,
    /// Declaradas que no existen o no están habilitadas para el agente.
    pub unavailable: Vec<String>,
}

/// Empareja `servidor:herramienta` (servidor por id o por nombre, sin
/// distinguir mayúsculas, igual que al ejecutar) con las herramientas del agente.
/// `allowed` son las que el workflow ya tenía permitidas.
fn classify(required: &[String], tools: &[AgentTool], allowed: &[(String, String)]) -> Grants {
    let mut grants = Grants::default();
    for label in required {
        let found = label.rsplit_once(':').and_then(|(server, tool)| {
            let server = server.trim();
            tools.iter().find(|candidate| {
                candidate.descriptor.name == tool.trim()
                    && (candidate.server.id == server
                        || candidate.server.name.to_lowercase() == server.to_lowercase())
            })
        });
        match found {
            None => grants.unavailable.push(label.clone()),
            Some(tool) => {
                let key = (tool.server.id.clone(), tool.descriptor.name.clone());
                if !tool.granted && !allowed.contains(&key) {
                    grants.missing.push(label.clone());
                }
                if !grants.tools.contains(&key) {
                    grants.tools.push(key);
                }
            }
        }
    }
    grants
}

/// Qué herramientas necesita `def` y cuáles son nuevas para la persona. `def` incluye a sus
/// sub-workflows ([`whole`]).
///
/// # Errores
/// Texto para la persona si no se puede leer el catálogo.
pub async fn check(
    db: &SqliteRepository,
    gateway: &ToolGateway,
    def: &Workflow,
) -> Result<Grants, String> {
    if def.permissions.mcp.is_empty() {
        return Ok(Grants::default());
    }
    // Un workflow corre solo: lo que envía o invita no puede quedar aprobado de antemano.
    let sending: Vec<&str> = def
        .permissions
        .mcp
        .iter()
        .filter(|label| {
            sends_to_others(
                label
                    .split_once(':')
                    .map_or(label.as_str(), |(_, tool)| tool),
            )
        })
        .map(String::as_str)
        .collect();
    if !sending.is_empty() {
        return Err(format!(
            "un workflow no puede enviar ni invitar a terceros: {}",
            sending.join(", ")
        ));
    }
    let failed = |_| "no se pudieron leer las herramientas MCP".to_owned();
    let tools = gateway
        .agent_tools(AGENT_PROFILE_ID)
        .await
        .map_err(failed)?;
    let allowed = db.workflow_tools(def.id.clone()).await.map_err(failed)?;
    Ok(classify(&def.permissions.mcp, &tools, &allowed))
}

/// Las herramientas y servidores que `def`, con sus sub-workflows, usa y que `profile` no
/// alcanza.
///
/// # Errores
/// Texto para el modelo si no se puede leer el catálogo.
pub async fn outside(
    db: &SqliteRepository,
    gateway: &ToolGateway,
    def: &Workflow,
    profile: &str,
) -> Result<Vec<String>, String> {
    let failed = |_| "no se pudieron leer las herramientas MCP".to_owned();
    let subs = sub_workflows(db, def).await;
    let tools = gateway.agent_tools(profile).await.map_err(failed)?;
    let all = with_sub_workflows(def, &subs);
    let mut outside = classify(&all.permissions.mcp, &tools, &[]).unavailable;
    // Leer un recurso no declara herramienta: se mira el servidor de cada nodo.
    let assigned = gateway.assigned_servers(profile).await.map_err(failed)?;
    let allowed: Vec<String> = gateway
        .servers()
        .await
        .map_err(failed)?
        .into_iter()
        .filter(|(item, _)| assigned.contains(&item.id))
        .flat_map(|(item, _)| [item.id, item.name.to_lowercase()])
        .collect();
    for node in std::iter::once(def)
        .chain(subs.0.values())
        .flat_map(|workflow| &workflow.nodes)
    {
        if split_kind(&node.kind).is_none_or(|(name, _)| name != "mcp.read_resource") {
            continue;
        }
        let server = node.params["server"].as_str().unwrap_or_default().trim();
        if !allowed.iter().any(|known| *known == server.to_lowercase()) {
            outside.push(format!("recursos de «{server}»"));
        }
    }
    Ok(outside)
}

/// Permite a ese workflow usar sus herramientas, y ninguna otra. Solo tras una decisión de la
/// persona o en un chat en Automático.
///
/// # Errores
/// Texto para la persona si no se pudo guardar.
pub async fn grant(db: &SqliteRepository, id: &str, grants: Grants) -> Result<(), String> {
    db.grant_workflow_tools(id.to_owned(), grants.tools)
        .await
        .map_err(|_| "no se pudo guardar el permiso de las herramientas".to_owned())
}

/// Mensaje para herramientas declaradas que no se pueden usar.
pub fn unavailable_message(labels: &[String]) -> String {
    format!(
        "habilitá estas herramientas en Ajustes > MCP antes de aprobar: {}",
        labels.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_tasks::{CatalogItem, CatalogKind};

    fn tool(server: &str, name: &str, tool: &str, granted: bool) -> AgentTool {
        AgentTool {
            server: CatalogItem {
                id: server.into(),
                name: name.into(),
                kind: CatalogKind::McpServer,
                version: "1".into(),
                read_only: false,
            },
            descriptor: serde_json::from_value(serde_json::json!({
                "name": tool, "description": "", "inputSchema": {},
                "annotations": {"readOnlyHint": true},
            }))
            .expect("descriptor"),
            granted,
            remote: false,
        }
    }

    #[test]
    fn only_enabled_tools_without_permission_are_missing() {
        let tools = [
            tool("s1", "Correo", "unread", false),
            tool("s1", "Correo", "send", true),
        ];
        let required = ["correo:unread", "s1:send", "correo:delete", "raro"].map(String::from);
        let grants = classify(&required, &tools, &[]);
        assert_eq!(grants.missing, ["correo:unread"]);
        assert_eq!(grants.unavailable, ["correo:delete", "raro"]);
        // El workflow recibe todas, también la que hoy es «siempre» del agente.
        assert_eq!(grants.tools.len(), 2);
        let allowed = [("s1".into(), "unread".into())];
        assert!(classify(&required, &tools, &allowed).missing.is_empty());
    }
}

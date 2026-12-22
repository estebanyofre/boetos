//! Permisos «siempre» de las herramientas MCP de un workflow (TK #67).
//!
//! Un workflow corre solo, así que cada herramienta de `permissions.mcp`
//! necesita el permiso «siempre». Se concede únicamente por una decisión de la
//! persona (tarjeta del panel o confirmación en la ventana de workflows).

use boetos_tasks::{AgentTool, ToolGateway};
use boetos_workflows::Workflow;

/// Estado de los permisos de las herramientas que declara un workflow.
#[derive(Debug, Default, PartialEq)]
pub struct Grants {
    /// Habilitadas y sin permiso: `(id del servidor, herramienta, etiqueta)`.
    pub missing: Vec<(String, String, String)>,
    /// Declaradas que no existen o no están habilitadas para el agente.
    pub unavailable: Vec<String>,
}

impl Grants {
    /// Las etiquetas `servidor:herramienta` sin permiso.
    pub fn missing_labels(&self) -> Vec<&str> {
        self.missing.iter().map(|(_, _, l)| l.as_str()).collect()
    }
}

/// Empareja `servidor:herramienta` (servidor por id o por nombre, sin
/// distinguir mayúsculas, igual que al ejecutar) con las herramientas del agente.
fn classify(required: &[String], tools: &[AgentTool]) -> Grants {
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
            Some(tool) if !tool.granted => grants.missing.push((
                tool.server.id.clone(),
                tool.descriptor.name.clone(),
                label.clone(),
            )),
            Some(_) => {}
        }
    }
    grants
}

/// Qué permisos le faltan a `def`.
///
/// # Errores
/// Texto para la persona si no se puede leer el catálogo.
pub async fn check(gateway: &ToolGateway, def: &Workflow) -> Result<Grants, String> {
    if def.permissions.mcp.is_empty() {
        return Ok(Grants::default());
    }
    let tools = gateway
        .agent_tools()
        .await
        .map_err(|_| "no se pudieron leer las herramientas MCP".to_owned())?;
    Ok(classify(&def.permissions.mcp, &tools))
}

/// Concede «siempre» a lo que falta. Solo tras una decisión de la persona.
///
/// # Errores
/// Texto para la persona si la herramienta cambió o dejó de estar habilitada.
pub async fn grant(gateway: &ToolGateway, grants: &Grants) -> Result<(), String> {
    for (server, tool, label) in &grants.missing {
        gateway
            .grant_tool(server.clone(), tool.clone())
            .await
            .map_err(|_| {
                format!("no se pudo dar el permiso de «{label}»: cambió la herramienta")
            })?;
    }
    Ok(())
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
        let grants = classify(&required, &tools);
        assert_eq!(
            grants.missing,
            [("s1".into(), "unread".into(), "correo:unread".into())]
        );
        assert_eq!(grants.unavailable, ["correo:delete", "raro"]);
    }
}

//! Skills por MCP contra un servidor local de la revisión `2026-07-28`.

use boetos_tasks::*;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const URI: &str = "skill://revisar/SKILL.md";

fn server() -> McpServerDefinition {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    McpServerDefinition {
        command: String::from_utf8(node.stdout).unwrap().trim().into(),
        args: vec![concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_modern.cjs").into()],
        ..Default::default()
    }
}

#[tokio::test]
async fn skills_need_approval_of_the_exact_manifest_and_matching_content() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    let gateway = ToolGateway::new(db.clone(), McpStdio::new(dir.path()), Vec::new, || 100);
    let token = CancellationToken::new();
    for id in ["uno", "dos"] {
        let item = CatalogItem {
            id: id.into(),
            name: id.into(),
            kind: CatalogKind::McpServer,
            version: "1".into(),
            read_only: false,
        };
        gateway.register(item, server()).await.unwrap();
        let tools = gateway.refresh(id.into(), &token).await.unwrap();
        assert_eq!(tools[0].name, "echo");
    }
    assert_eq!(
        gateway.instructions("uno".into()).await.unwrap().as_deref(),
        Some("Usá echo.")
    );
    assert!(matches!(
        gateway.skills(AGENT_PROFILE_ID, "uno", &token).await,
        Err(GatewayError::Denied)
    ));
    for id in ["uno", "dos"] {
        db.assign_item(AGENT_PROFILE_ID, id, 100).await.unwrap();
    }

    let listed = gateway
        .skills(AGENT_PROFILE_ID, "uno", &token)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1, "la entrada rota se omite");
    let skill = gateway
        .skill(AGENT_PROFILE_ID, "uno", URI, &token)
        .await
        .unwrap();
    assert!(matches!(
        gateway
            .read_skill(AGENT_PROFILE_ID, "uno", &skill, None, true, &token)
            .await,
        Err(GatewayError::Denied)
    ));
    gateway
        .approve_skill("uno".into(), URI.into(), skill.manifest())
        .await
        .unwrap();
    let text = gateway
        .read_skill(AGENT_PROFILE_ID, "uno", &skill, None, true, &token)
        .await
        .unwrap();
    assert!(text.ends_with("Pasos.\n"));
    // La aprobación de un servidor no vale para otro con la misma skill.
    assert!(!gateway.skill_approved("dos", &skill).await.unwrap());
    let approved = gateway.approved_skills().await.unwrap();
    assert_eq!(approved.len(), 1);
    assert_eq!(
        (approved[0].0.as_str(), approved[0].2.as_str()),
        ("uno", URI)
    );

    // La pasarela lanza los servidores en su directorio de trabajo.
    std::fs::write(dir.path().join("tampered"), "").unwrap();
    assert!(matches!(
        gateway
            .read_skill(AGENT_PROFILE_ID, "uno", &skill, None, true, &token)
            .await,
        Err(GatewayError::Transport)
    ));
    std::fs::remove_file(dir.path().join("tampered")).unwrap();

    std::fs::write(dir.path().join("changed"), "").unwrap();
    let changed = gateway
        .skill(AGENT_PROFILE_ID, "uno", URI, &token)
        .await
        .unwrap();
    assert!(!gateway.skill_approved("uno", &changed).await.unwrap());
    std::fs::remove_file(dir.path().join("changed")).unwrap();

    // Revocarla la vuelve a pedir y corta la lectura.
    gateway
        .revoke_skill("uno".into(), URI.into())
        .await
        .unwrap();
    assert!(gateway.approved_skills().await.unwrap().is_empty());
    assert!(matches!(
        gateway
            .read_skill(AGENT_PROFILE_ID, "uno", &skill, None, true, &token)
            .await,
        Err(GatewayError::Denied)
    ));
}

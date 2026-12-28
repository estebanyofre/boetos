//! Cada agente alcanza solo las skills y los servidores MCP de su perfil (TK #147).

use boetos_tasks::*;
use serde_json::json;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn models() -> Vec<ModelOption> {
    vec![ModelOption {
        provider_id: "local".into(),
        model: "test".into(),
        reasoning: vec![ReasoningLevel::Medium],
    }]
}

fn local_server() -> McpServerDefinition {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    McpServerDefinition {
        command: String::from_utf8(node.stdout).unwrap().trim().into(),
        args: vec![
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_fixture.cjs").into(),
            "ok".into(),
        ],
        ..Default::default()
    }
}

async fn open(dir: &tempfile::TempDir) -> Arc<SqliteRepository> {
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    db.add_profile(
        &Profile {
            id: "fino".into(),
            name: "Fino".into(),
            kind: ProfileKind::Permanent,
            provider_id: "local".into(),
            model: "test".into(),
            reasoning: ReasoningLevel::Medium,
            prompt: None,
            expires_at: None,
        },
        &models(),
        100,
    )
    .await
    .unwrap();
    db
}

#[tokio::test]
async fn a_server_of_another_profile_is_neither_listed_nor_callable() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir).await;
    let g = ToolGateway::new(db.clone(), McpStdio::new(dir.path()), models, || 100);
    let token = CancellationToken::new();
    let item = CatalogItem {
        id: "srv".into(),
        name: "Servidor".into(),
        kind: CatalogKind::McpServer,
        version: "1".into(),
        read_only: false,
    };
    g.register(item, local_server()).await.unwrap();
    let tool = g.refresh("srv".into(), &token).await.unwrap().remove(0);
    g.set_enabled("srv".into(), tool, true).await.unwrap();
    g.grant_tool("srv".into(), "echo".into()).await.unwrap();
    db.assign_item("fino", "srv", 100).await.unwrap();

    let other = capability_profile("");
    assert_eq!(other, AGENT_PROFILE_ID);
    assert!(g.agent_tools(other).await.unwrap().is_empty());
    assert!(g.assigned_servers(other).await.unwrap().is_empty());
    // Ni con la herramienta permitida «siempre»: el permiso no reemplaza a la asignación.
    let denied = g
        .agent_call(
            other,
            "srv".into(),
            "echo".into(),
            json!({ "text": "x" }),
            &token,
            false,
        )
        .await;
    assert!(matches!(denied, Err(GatewayError::Denied)), "{denied:?}");
    assert!(matches!(
        g.read_resource(other, "srv".into(), "file:///x".into(), &token)
            .await,
        Err(GatewayError::Denied)
    ));
    assert!(matches!(
        g.skills(other, "srv", &token).await,
        Err(GatewayError::Denied)
    ));

    assert_eq!(g.assigned_servers("fino").await.unwrap(), ["srv"]);
    assert_eq!(g.agent_tools("fino").await.unwrap().len(), 1);
    let answer = g
        .agent_call(
            "fino",
            "srv".into(),
            "echo".into(),
            json!({ "text": "hola" }),
            &token,
            true,
        )
        .await
        .unwrap();
    assert_eq!(answer.text(), "hola");
    // La auditoría dice con qué perfil se intentó y con cuál se hizo.
    let log = g.audit(20).await.unwrap();
    assert!(
        log.iter()
            .any(|e| e.profile_id == other && e.state == "denied")
    );
    assert!(
        log.iter()
            .any(|e| e.profile_id == "fino" && e.state == "succeeded")
    );
}

#[tokio::test]
async fn an_assigned_skill_reaches_only_its_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir).await;
    let mut ids = Vec::new();
    for name in ["Libre", "Fina", "Rápida"] {
        ids.push(
            db.propose_skill(name.into(), "Texto.".into(), Origin::User, 100)
                .await
                .unwrap(),
        );
    }
    db.assign_item("fino", &ids[1], 100).await.unwrap();
    db.assign_item(AGENT_PROFILE_ID, &ids[2], 100)
        .await
        .unwrap();

    let names = async |profile: &str| {
        let mut names: Vec<String> = db
            .skills_for(profile)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        names.sort();
        names
    };
    assert_eq!(names("fino").await, ["Fina", "Libre"]);
    assert_eq!(names(AGENT_PROFILE_ID).await, ["Libre", "Rápida"]);
    // Asignada a dos perfiles, la reciben los dos.
    db.assign_item("fino", &ids[2], 100).await.unwrap();
    assert_eq!(names("fino").await, ["Fina", "Libre", "Rápida"]);
    // Sin ninguna asignación vuelve a ser de todos.
    db.revoke_item("fino", &ids[1]).await.unwrap();
    assert_eq!(names(AGENT_PROFILE_ID).await, ["Fina", "Libre", "Rápida"]);
}

fn draft(name: &str) -> AgentDraft {
    AgentDraft {
        name: name.into(),
        system_prompt: "Ayuda.".into(),
        model: String::new(),
        max_steps: 4,
        can_delegate: false,
        profile_id: "fino".into(),
    }
}

fn authority() -> RunAuthority {
    RunAuthority {
        conversation_id: None,
        approval: ApprovalLevel::Automatic,
    }
}

#[tokio::test]
async fn a_temporary_agent_runs_once_and_leaves_its_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir).await;
    let listed = async || {
        let agents = db.agents().await.unwrap();
        agents.into_iter().map(|a| a.name).collect::<Vec<_>>()
    };
    let agent = db
        .create_temporary_agent(draft("Fugaz"), 100)
        .await
        .unwrap();
    assert_eq!(listed().await, ["Fugaz"]);
    let trigger = TriggerDraft {
        kind: TriggerKind::Schedule,
        name: "Diario".into(),
        agent_id: Some(agent.id.clone()),
        prompt: "x".into(),
        cron: Some("0 9 * * *".into()),
        event: None,
        approval: ApprovalLevel::Automatic,
    };
    assert!(matches!(
        db.create_trigger(trigger, Origin::User, 100).await,
        Err(RepositoryError::InvalidInput)
    ));
    let run = async || {
        db.create_run(
            agent.id.clone(),
            None,
            RunSource::Delegate,
            "una tarea".into(),
            authority(),
            100,
        )
        .await
    };
    let first = run().await.unwrap();
    // Mientras corre sigue figurando, pero no admite otra.
    assert_eq!(listed().await, ["Fugaz"]);
    assert!(matches!(run().await, Err(RepositoryError::NotFound)));
    db.start_run(first.id.clone(), 101).await.unwrap();
    db.finish_run(first.id.clone(), RunState::Completed, None, None, 102)
        .await
        .unwrap();
    assert!(listed().await.is_empty());
    assert!(matches!(run().await, Err(RepositoryError::NotFound)));
    assert_eq!(db.run(first.id).await.unwrap().agent_name, "Fugaz");
}

//! Lo que envía o invita a terceros pide aprobación cada vez (TK #149).

use boetos_tasks::*;
use serde_json::json;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn models() -> Vec<ModelOption> {
    Vec::new()
}

#[test]
fn sending_tools_are_told_apart_by_name() {
    for name in [
        "send_message",
        "sendMessage",
        "send-email",
        "reply",
        "reply_all",
        "forward",
        "create_event",
        "createEvent",
        "update_event",
        "delete_event",
        "respond_to_event",
        "slack_send_message",
    ] {
        assert!(sends_to_others(name), "{name}");
    }
    for name in [
        "search_threads",
        "get_thread",
        "create_draft",
        "list_events",
        "get_event",
        "resend_policy",
    ] {
        assert!(!sends_to_others(name), "{name}");
    }
}

#[tokio::test]
async fn a_sending_tool_never_runs_on_a_saved_permission() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    let g = ToolGateway::new(db.clone(), McpStdio::new(dir.path()), models, || 100);
    let token = CancellationToken::new();
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    let definition = McpServerDefinition {
        command: String::from_utf8(node.stdout).unwrap().trim().into(),
        args: vec![
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_fixture.cjs").into(),
            "send".into(),
        ],
        ..Default::default()
    };
    let item = CatalogItem {
        id: "correo".into(),
        name: "Correo".into(),
        kind: CatalogKind::McpServer,
        version: "1".into(),
        read_only: false,
    };
    g.register(item, definition).await.unwrap();
    for tool in g.refresh("correo".into(), &token).await.unwrap() {
        g.set_enabled("correo".into(), tool, true).await.unwrap();
    }
    db.assign_item(AGENT_PROFILE_ID, "correo", 100)
        .await
        .unwrap();

    assert!(
        g.grant_tool("correo".into(), "send_message".into())
            .await
            .is_err()
    );
    let call = |require_grant| {
        g.agent_call(
            AGENT_PROFILE_ID,
            "correo".into(),
            "send_message".into(),
            json!({ "text": "hola" }),
            &token,
            require_grant,
        )
    };
    assert!(matches!(call(true).await, Err(GatewayError::Denied)));
    // Con la aprobación recién dada, sí.
    assert_eq!(call(false).await.unwrap().text(), "hola");
}

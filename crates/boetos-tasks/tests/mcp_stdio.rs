use boetos_tasks::*;
use serde_json::json;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Usa Node del proyecto como servidor local; no requiere descargar paquetes.
fn server(mode: &str) -> McpServerDefinition {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    McpServerDefinition {
        command: String::from_utf8(node.stdout).unwrap().trim().into(),
        args: vec![
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_fixture.cjs").into(),
            mode.into(),
        ],
    }
}

#[tokio::test]
async fn negotiated_tools_and_call() {
    let dir = tempfile::tempdir().unwrap();
    let client = McpStdio::new(dir.path());
    let token = CancellationToken::new();
    let definition = server("ok");
    let tools = client.list_tools(&definition, &token).await.unwrap();
    assert_eq!(
        tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["echo", "fail"]
    );
    let args = json!({"text":"hola\n\"Boetos\""});
    let result = client
        .call_tool(&definition, "echo", &args, &token)
        .await
        .unwrap();
    assert_eq!(result.text(), args["text"].as_str().unwrap());
    assert!(
        client
            .call_tool(&definition, "fail", &args, &token)
            .await
            .unwrap()
            .is_error
    );
}

#[tokio::test]
async fn rejects_invalid_servers_and_bounds_wait() {
    let dir = tempfile::tempdir().unwrap();
    let client =
        McpStdio::with_timeouts(dir.path(), Duration::from_secs(2), Duration::from_secs(1));
    let token = CancellationToken::new();
    for mode in ["invalid", "oversize", "duplicate", "wrong_id", "version"] {
        assert!(
            matches!(
                client.list_tools(&server(mode), &token).await,
                Err(TransportError::Protocol(_))
            ),
            "{mode}"
        );
    }
    let slow = server("hang");
    assert_eq!(
        client.list_tools(&slow, &token).await,
        Err(TransportError::Timeout)
    );
    let stop = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        token.cancel()
    };
    let (result, ()) = tokio::join!(client.list_tools(&slow, &token), stop);
    assert_eq!(result, Err(TransportError::Cancelled));
}

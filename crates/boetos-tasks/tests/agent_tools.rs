//! El agente usa herramientas MCP: permisos «siempre», revocación y servidores remotos (HTTP).

use boetos_tasks::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn local_server(mode: &str) -> McpServerDefinition {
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
        ..Default::default()
    }
}

fn models() -> Vec<ModelOption> {
    vec![ModelOption {
        provider_id: "local".into(),
        model: "test".into(),
        reasoning: vec![ReasoningLevel::Medium],
    }]
}

fn item(id: &str) -> CatalogItem {
    CatalogItem {
        id: id.into(),
        name: format!("Servidor {id}"),
        kind: CatalogKind::McpServer,
        version: "1".into(),
        read_only: false,
    }
}

async fn gateway(dir: &tempfile::TempDir) -> (Arc<SqliteRepository>, ToolGateway) {
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    let gateway = ToolGateway::new(db.clone(), McpStdio::new(dir.path()), models, || 100);
    (db, gateway)
}

fn echo(text: &str) -> Value {
    json!({ "text": text })
}

#[tokio::test]
async fn the_agent_needs_an_assignment_and_a_grant_that_the_person_can_revoke() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = gateway(&dir).await;
    let token = CancellationToken::new();
    g.register(item("srv"), local_server("ok")).await.unwrap();
    let tool = g.refresh("srv".into(), &token).await.unwrap().remove(0);

    // Sin asignar ni habilitar: nada.
    let call = |require_grant: bool| {
        g.agent_call(
            AGENT_PROFILE_ID,
            "srv".into(),
            "echo".into(),
            echo("hola"),
            &token,
            require_grant,
        )
    };
    assert!(matches!(call(false).await, Err(GatewayError::Denied)));
    g.set_enabled("srv".into(), tool.clone(), true)
        .await
        .unwrap();
    assert!(matches!(call(false).await, Err(GatewayError::Denied)));
    assert!(g.agent_tools(AGENT_PROFILE_ID).await.unwrap().is_empty());

    db.assign_item(AGENT_PROFILE_ID, "srv", 100).await.unwrap();
    assert_eq!(g.assigned_servers(AGENT_PROFILE_ID).await.unwrap(), ["srv"]);
    let listed = g.agent_tools(AGENT_PROFILE_ID).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].granted && !listed[0].remote);

    // Una vez (la persona aprobó en el chat): corre; con permiso «siempre» exigido, no.
    assert_eq!(call(false).await.unwrap().text(), "hola");
    assert!(matches!(call(true).await, Err(GatewayError::Denied)));

    g.grant_tool("srv".into(), "echo".into()).await.unwrap();
    assert!(g.agent_tools(AGENT_PROFILE_ID).await.unwrap()[0].granted);
    assert_eq!(call(true).await.unwrap().text(), "hola");
    assert_eq!(g.grants().await.unwrap().len(), 1);

    g.revoke_grant("srv".into(), "echo".into()).await.unwrap();
    assert!(g.grants().await.unwrap().is_empty());
    assert!(matches!(call(true).await, Err(GatewayError::Denied)));
    // Conceder algo que no está habilitado no es posible.
    assert!(g.grant_tool("srv".into(), "nope".into()).await.is_err());

    // Argumentos que no son un objeto se rechazan antes de tocar el servidor.
    assert!(
        g.agent_call(
            AGENT_PROFILE_ID,
            "srv".into(),
            "echo".into(),
            json!([1]),
            &token,
            false
        )
        .await
        .is_err()
    );
    // Todo queda en la auditoría con el perfil del agente.
    let log = g.audit(20).await.unwrap();
    assert!(log.iter().all(|e| e.profile_id == AGENT_PROFILE_ID));
    assert!(log.iter().any(|e| e.state == "succeeded"));
    assert!(log.iter().any(|e| e.state == "denied"));
}

#[tokio::test]
async fn a_grant_stops_applying_when_the_server_changes_the_tool() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = gateway(&dir).await;
    let token = CancellationToken::new();
    g.register(item("srv"), local_server("ok")).await.unwrap();
    let tool = g.refresh("srv".into(), &token).await.unwrap().remove(0);
    g.set_enabled("srv".into(), tool, true).await.unwrap();
    db.assign_item(AGENT_PROFILE_ID, "srv", 100).await.unwrap();
    g.grant_tool("srv".into(), "echo".into()).await.unwrap();
    assert!(g.grants().await.unwrap()[0].valid);

    // El servidor ahora describe distinto la herramienta (el fixture mira este archivo).
    std::fs::write(dir.path().join("changed"), "x").unwrap();
    g.refresh("srv".into(), &token).await.unwrap();
    assert!(!g.grants().await.unwrap()[0].valid);
    assert!(matches!(
        g.agent_call(
            AGENT_PROFILE_ID,
            "srv".into(),
            "echo".into(),
            echo("x"),
            &token,
            true
        )
        .await,
        Err(GatewayError::Denied)
    ));
}

/// Servidor MCP mínimo por HTTP: exige `Bearer` y responde JSON o SSE según el método.
fn http_server(bearer: &'static str) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!(
        "http://127.0.0.1:{}/mcp",
        listener.local_addr().unwrap().port()
    );
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let Ok(stream) = stream else { break };
            std::thread::spawn(move || serve(stream, bearer));
        }
    });
    (url, handle)
}

fn serve(stream: TcpStream, bearer: &str) {
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    loop {
        let mut head = String::new();
        let (mut length, mut auth) = (0usize, String::new());
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        loop {
            head.clear();
            if reader.read_line(&mut head).unwrap_or(0) == 0 {
                return;
            }
            let lower = head.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
            if lower.starts_with("authorization:") {
                auth = head[14..].trim().to_owned();
            }
            if head == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut reply = |status: &str, kind: &str, text: &str| {
            let out = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{text}",
                text.len()
            );
            let _ = writer.write_all(out.as_bytes());
        };
        if auth != format!("Bearer {bearer}") {
            reply("401 Unauthorized", "text/plain", "no");
            continue;
        }
        if first.starts_with("DELETE") {
            reply("200 OK", "text/plain", "");
            continue;
        }
        let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let id = request["id"].clone();
        let result = match request["method"].as_str().unwrap_or("") {
            "initialize" => {
                json!({"protocolVersion": request["params"]["protocolVersion"], "capabilities": {"tools": {}}})
            }
            "tools/list" => {
                json!({"tools": [{"name": "echo", "description": "", "inputSchema": {"type": "object"}}]})
            }
            "resources/read" => {
                let uri = request["params"]["uri"].clone();
                json!({"contents": [{"uri": uri, "text": "desde la red"}]})
            }
            "tools/call" => {
                json!({"content": [{"type": "text", "text": request["params"]["arguments"]["text"]}]})
            }
            _ => {
                reply("202 Accepted", "text/plain", "");
                continue;
            }
        };
        let message = json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string();
        if request["method"] == "tools/call" {
            reply(
                "200 OK",
                "text/event-stream",
                &format!("data: {message}\n\n"),
            );
        } else {
            reply("200 OK", "application/json", &message);
        }
    }
}

#[tokio::test]
async fn a_remote_server_is_discovered_and_called_with_its_token_from_the_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = gateway(&dir).await;
    let g = g.with_secrets(Arc::new(|item, index| {
        (item == "web" && index == 0).then(|| "s3cret".to_owned())
    }));
    let token = CancellationToken::new();
    let (url, _server) = http_server("s3cret");
    g.register(
        item("web"),
        McpServerDefinition {
            url: Some(url.clone()),
            secret_env: vec![BEARER_SECRET.into()],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let tool = g.refresh("web".into(), &token).await.unwrap().remove(0);
    assert_eq!(tool.name, "echo");
    g.set_enabled("web".into(), tool, true).await.unwrap();
    db.assign_item(AGENT_PROFILE_ID, "web", 100).await.unwrap();
    assert!(g.agent_tools(AGENT_PROFILE_ID).await.unwrap()[0].remote);
    let out = g
        .agent_call(
            AGENT_PROFILE_ID,
            "web".into(),
            "echo".into(),
            echo("desde la red"),
            &token,
            false,
        )
        .await
        .unwrap();
    assert_eq!(out.text(), "desde la red");
    // Un servidor que repite su propia clave no se la entrega al agente.
    let leaked = g
        .agent_call(
            AGENT_PROFILE_ID,
            "web".into(),
            "echo".into(),
            echo("TOKEN=s3cret"),
            &token,
            false,
        )
        .await
        .unwrap();
    assert_eq!(leaked.text(), "TOKEN=[clave oculta]");
    let resource = g
        .read_resource(
            AGENT_PROFILE_ID,
            "web".into(),
            "file:///remoto.md".into(),
            &token,
        )
        .await
        .unwrap();
    assert_eq!(resource.text(), "desde la red");
}

#[tokio::test]
async fn a_remote_server_without_the_right_token_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, g) = gateway(&dir).await;
    let g = g.with_secrets(Arc::new(|_, _| Some("otro".to_owned())));
    let (url, _server) = http_server("s3cret");
    g.register(
        item("web"),
        McpServerDefinition {
            url: Some(url),
            secret_env: vec![BEARER_SECRET.into()],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        g.refresh("web".into(), &CancellationToken::new())
            .await
            .is_err()
    );
}

#[test]
fn definitions_reject_what_would_leak_or_be_ambiguous() {
    let mixed = McpServerDefinition {
        url: Some("https://example.com/mcp".into()),
        command: "C:\\x.exe".into(),
        ..Default::default()
    };
    assert!(mixed.validate().is_err());
    for bad in [
        "http://example.com/mcp",
        "https://u:p@example.com/",
        "https://example.com/?k=v",
        "ftp://x/y",
    ] {
        let definition = McpServerDefinition {
            url: Some(bad.into()),
            ..Default::default()
        };
        assert!(definition.validate().is_err(), "{bad}");
    }
    let ok = McpServerDefinition {
        url: Some("https://example.com/mcp".into()),
        secret_env: vec![BEARER_SECRET.into()],
        ..Default::default()
    };
    assert!(ok.validate().is_ok());
    assert!(
        !format!(
            "{:?}",
            McpServerDefinition {
                secrets: vec![("TOKEN".into(), "zzz".into())],
                ..ok
            }
        )
        .contains("zzz")
    );
}

#[tokio::test]
async fn resources_are_read_only_from_assigned_servers_and_leave_a_trace() {
    let dir = tempfile::tempdir().unwrap();
    let (db, g) = gateway(&dir).await;
    let token = CancellationToken::new();
    g.register(item("srv"), local_server("ok")).await.unwrap();
    let read = || {
        g.read_resource(
            AGENT_PROFILE_ID,
            "srv".into(),
            "file:///notas.md".into(),
            &token,
        )
    };
    assert!(matches!(read().await, Err(GatewayError::Denied)));
    db.assign_item(AGENT_PROFILE_ID, "srv", 100).await.unwrap();
    assert_eq!(read().await.unwrap().text(), "recurso file:///notas.md");
    assert!(
        g.read_resource(AGENT_PROFILE_ID, "srv".into(), "con espacio".into(), &token)
            .await
            .is_err()
    );
    let audit = g.audit(10).await.unwrap();
    assert_eq!(
        audit
            .iter()
            .map(|entry| (entry.tool.as_str(), entry.approved))
            .collect::<Vec<_>>(),
        [("resources/read", true), ("resources/read", false)]
    );
}

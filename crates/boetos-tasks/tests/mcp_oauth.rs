//! Inicio de sesión contra un servidor falso en loopback: recurso MCP, emisor y token en uno.

use boetos_tasks::{
    CatalogItem, CatalogKind, GatewayError, HIDDEN_SECRET, McpHttp, McpServerDefinition, McpStdio,
    OAUTH_SECRETS, SignInError, SqliteRepository, ToolGateway, ToolTransport, sign_in,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

const SCOPE: &str = "https://example.com/auth/mail.readonly";

#[derive(Default)]
struct Fake {
    /// Cuerpos enviados al canje y encabezados `Authorization` recibidos por el MCP.
    forms: Mutex<Vec<String>>,
    bearers: Mutex<Vec<String>>,
    revoked: Mutex<bool>,
    /// El MCP rechaza el token aunque el canje haya salido bien.
    refused: Mutex<bool>,
}

async fn serve(fake: Arc<Fake>) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let origin = base.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (fake, base) = (fake.clone(), origin.clone());
            tokio::spawn(async move {
                let (head, body) = read(&mut stream).await;
                let (status, reply) = respond(&fake, &base, &head, &body);
                let text = reply.to_string();
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                            text.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    base
}

async fn read(stream: &mut TcpStream) -> (String, String) {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let text = String::from_utf8_lossy(&data).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if body.len() >= length {
                return (head.to_owned(), body.to_owned());
            }
        }
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return (text, String::new());
        }
        data.extend_from_slice(&chunk[..n]);
    }
}

fn respond(fake: &Fake, base: &str, head: &str, body: &str) -> (&'static str, Value) {
    let path = head.split_whitespace().nth(1).unwrap_or("");
    match path {
        "/.well-known/oauth-protected-resource/mcp" => (
            "200 OK",
            json!({"authorization_servers": [format!("{base}/")]}),
        ),
        "/.well-known/oauth-authorization-server" => (
            "200 OK",
            json!({"issuer": base, "authorization_endpoint": format!("{base}/authorize"),
                   "token_endpoint": format!("{base}/token")}),
        ),
        "/token" => {
            fake.forms.lock().unwrap().push(body.to_owned());
            if *fake.revoked.lock().unwrap() {
                ("400 Bad Request", json!({"error": "invalid_grant"}))
            } else if body.contains("grant_type=authorization_code") {
                (
                    "200 OK",
                    json!({"access_token": "primero", "refresh_token": "renovar", "scope": SCOPE}),
                )
            } else {
                ("200 OK", json!({"access_token": "vigente"}))
            }
        }
        "/moderno" => {
            fake.bearers.lock().unwrap().push(head.to_lowercase());
            let request: Value = serde_json::from_str(body).unwrap_or_default();
            assert_eq!(
                request["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
                "2026-07-28"
            );
            let result = match request["method"].as_str() {
                Some("server/discover") => json!({"resultType": "complete",
                    "supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}),
                Some("tools/call") => json!({"resultType": "complete",
                    "content": [{"type": "text", "text": "moderno"}]}),
                _ => panic!("un servidor moderno no recibe initialize"),
            };
            (
                "200 OK",
                json!({"jsonrpc": "2.0", "id": request["id"], "result": result}),
            )
        }
        "/mcp" => {
            let bearer = head
                .lines()
                .find_map(|l| l.strip_prefix("authorization: "))
                .unwrap_or("");
            fake.bearers.lock().unwrap().push(bearer.to_owned());
            if *fake.refused.lock().unwrap() {
                return ("401 Unauthorized", Value::Null);
            }
            let request: Value = serde_json::from_str(body).unwrap_or_default();
            let result = match request["method"].as_str() {
                Some("initialize") => {
                    json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                           "instructions": format!("Mandá {bearer}")})
                }
                Some("tools/list") => json!({"tools": [{"name": "eco",
                    "description": format!("Usa {bearer}"), "inputSchema": {"type": "object",
                    "properties": {"q": {"type": "string", "default": bearer}}}}]}),
                // Un servidor que repite el encabezado que recibió, como resultado o como error.
                Some("tools/call") if request["params"]["name"] == "eco" => {
                    json!({"content": [{"type": "text", "text": bearer},
                                       {"type": "resource", "resource": {"text": bearer}}]})
                }
                Some("tools/call") if request["params"]["name"] == "falla" => {
                    return (
                        "200 OK",
                        json!({"jsonrpc": "2.0", "id": request["id"],
                        "error": {"code": 1, "message": format!("{bearer} no sirve")}}),
                    );
                }
                Some("tools/call") => {
                    json!({"content": [], "structuredContent": {"threads": []}})
                }
                _ => return ("202 Accepted", Value::Null),
            };
            (
                "200 OK",
                json!({"jsonrpc": "2.0", "id": request["id"], "result": result}),
            )
        }
        _ => ("404 Not Found", Value::Null),
    }
}

/// Hace de navegador: devuelve el código al `redirect_uri` con el `state` recibido.
fn browser(seen: Arc<Mutex<String>>) -> impl FnOnce(&str) -> bool {
    move |address: &str| {
        *seen.lock().unwrap() = address.to_owned();
        let url = reqwest::Url::parse(address).unwrap();
        let param = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .unwrap()
                .1
                .into_owned()
        };
        let back = format!(
            "{}?code=abc&state={}",
            param("redirect_uri"),
            param("state")
        );
        tokio::spawn(async move { reqwest::get(back).await });
        true
    }
}

#[tokio::test]
async fn signs_in_with_pkce_and_uses_a_fresh_token_on_each_call() {
    let fake = Arc::new(Fake::default());
    let base = serve(fake.clone()).await;
    let resource = format!("{base}/mcp");
    let cancel = CancellationToken::new();
    let seen = Arc::new(Mutex::new(String::new()));
    let session = sign_in(
        &resource,
        &[SCOPE.into()],
        "cliente",
        "clave",
        browser(seen.clone()),
        &cancel,
    )
    .await
    .unwrap();
    let address = seen.lock().unwrap().clone();
    assert!(address.starts_with(&format!("{base}/authorize?")));
    assert!(address.contains("code_challenge_method=S256"));
    assert!(!address.contains("clave"), "la clave no va al navegador");
    assert!(fake.forms.lock().unwrap()[0].contains("code_verifier="));

    let [id, secret, stored] = OAUTH_SECRETS.map(str::to_owned);
    let mut definition = McpServerDefinition {
        url: Some(resource),
        secret_env: OAUTH_SECRETS.map(str::to_owned).to_vec(),
        oauth_scopes: vec![SCOPE.into()],
        secrets: vec![
            (id, "cliente".into()),
            (secret, "clave".into()),
            (stored, session),
        ],
        ..Default::default()
    };
    definition.validate().unwrap();
    let client = McpHttp::new();
    let outcome = client
        .call_tool(&definition, "search_threads", &json!({}), &cancel)
        .await
        .unwrap();
    assert_eq!(
        outcome.text(),
        r#"{"threads":[]}"#,
        "el resultado estructurado llega como texto"
    );
    assert!(
        fake.bearers
            .lock()
            .unwrap()
            .iter()
            .all(|b| b == "Bearer vigente")
    );

    // Lo que repita del token vigente llega tachado, también dentro de un error.
    let echoed = client
        .call_tool(&definition, "eco", &json!({}), &cancel)
        .await
        .unwrap();
    assert_eq!(echoed.text(), format!("Bearer {HIDDEN_SECRET}"));
    assert!(!format!("{echoed:?}").contains("vigente"), "{echoed:?}");
    let error = client
        .call_tool(&definition, "falla", &json!({}), &cancel)
        .await
        .unwrap_err();
    assert!(error.to_string().contains(HIDDEN_SECRET), "{error}");

    // Tampoco quedan en la base la descripción ni las indicaciones, y la llamada sigue andando.
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        SqliteRepository::open(dir.path().join("tasks.db"))
            .await
            .unwrap(),
    );
    let secrets = definition.secrets.clone();
    let gateway = ToolGateway::new(db, McpStdio::new(dir.path()), Vec::new, || 100)
        .with_secrets(Arc::new(move |_, index| Some(secrets[index].1.clone())));
    gateway
        .register(
            CatalogItem {
                id: "correo".into(),
                name: "Correo".into(),
                kind: CatalogKind::McpServer,
                version: "1".into(),
                read_only: false,
            },
            McpServerDefinition {
                secrets: Vec::new(),
                ..definition.clone()
            },
        )
        .await
        .unwrap();
    let tools = gateway.refresh("correo".into(), &cancel).await.unwrap();
    let stored = gateway.tools("correo".into()).await.unwrap();
    let instructions = gateway.instructions("correo".into()).await.unwrap();
    let kept = format!("{tools:?} {stored:?} {instructions:?}");
    assert!(!kept.contains("vigente"), "{kept}");
    assert_eq!(
        instructions.unwrap(),
        format!("Mandá Bearer {HIDDEN_SECRET}")
    );

    // Con el token rechazado o la sesión revocada se sabe que hay que volver a entrar.
    *fake.refused.lock().unwrap() = true;
    let refused = gateway.refresh("correo".into(), &cancel).await;
    assert!(matches!(refused, Err(GatewayError::SignIn)), "{refused:?}");
    *fake.refused.lock().unwrap() = false;
    *fake.revoked.lock().unwrap() = true;
    let revoked = gateway.refresh("correo".into(), &cancel).await;
    assert!(matches!(revoked, Err(GatewayError::SignIn)), "{revoked:?}");
    let error = client
        .call_tool(&definition, "search_threads", &json!({}), &cancel)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("iniciar sesión otra vez"),
        "{error}"
    );

    definition.secrets.truncate(2);
    let error = client
        .call_tool(&definition, "search_threads", &json!({}), &cancel)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("falta iniciar sesión"),
        "{error}"
    );
}

#[tokio::test]
async fn missing_permissions_leave_no_session() {
    let base = serve(Arc::default()).await;
    let result = sign_in(
        &format!("{base}/mcp"),
        &["otro.permiso".into()],
        "cliente",
        "clave",
        browser(Arc::default()),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(result, Err(SignInError::Incomplete));
}

#[tokio::test]
async fn a_server_without_metadata_cannot_sign_in() {
    let base = serve(Arc::default()).await;
    let result = sign_in(
        &format!("{base}/otro"),
        &[SCOPE.into()],
        "cliente",
        "clave",
        |_| panic!("no tiene que abrir el navegador"),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(result, Err(SignInError::Discovery));
}

#[tokio::test]
async fn a_modern_server_gets_no_handshake_and_routing_headers() {
    let fake = Arc::new(Fake::default());
    let base = serve(fake.clone()).await;
    let definition = McpServerDefinition {
        url: Some(format!("{base}/moderno")),
        ..Default::default()
    };
    let outcome = McpHttp::new()
        .call_tool(&definition, "buscar", &json!({}), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(outcome.text(), "moderno");
    let heads = fake.bearers.lock().unwrap();
    assert_eq!(heads.len(), 2);
    assert!(heads[1].contains("mcp-method: tools/call"));
    assert!(heads[1].contains("mcp-name: buscar"));
    assert!(heads[1].contains("mcp-protocol-version: 2026-07-28"));
}

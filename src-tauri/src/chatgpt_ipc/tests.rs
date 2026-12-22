use boetos_provider::oauth::PLAN_SCOPE;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;

/// Servidor de tokens y revocación simulado: contesta todo igual y cuenta los pedidos.
async fn server(status: u16, body: &'static str) -> (Endpoints, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = vec![0u8; 16 * 1024];
            let n = socket.read(&mut buffer).await.unwrap_or(0);
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buffer[..n]).into_owned());
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });
    let endpoints = Endpoints {
        issuer: base.clone(),
        authorize: format!("{base}/authorize"),
        token: format!("{base}/token"),
        revoke: format!("{base}/revoke"),
        jwks: format!("{base}/jwks"),
    };
    (endpoints, seen)
}

fn account(expires_at: u64, scope: &str, access: &str) -> Account {
    Account {
        client_id: "oaiapp_1".into(),
        identity: Identity {
            subject: "user-1".into(),
            email: Some("p@example.com".into()),
        },
        tokens: Some(Tokens {
            access_token: access.into(),
            refresh_token: Some("ref-1".into()),
            id_token: "id".into(),
            scopes: vec![scope.into()],
            expires_at,
        }),
        welcomed: false,
    }
}

/// Servicio con la sesión ya guardada, para las pruebas del chat y las propias.
pub(crate) fn signed_in(store: Arc<CredentialStore>, access: &str) -> ChatGpt {
    let saved = account(oauth::now_secs() + 3600, PLAN_SCOPE, access);
    write_parts(&store, &serde_json::to_string(&saved).unwrap()).unwrap();
    let dead = Endpoints {
        token: "http://127.0.0.1:1/token".into(),
        ..Endpoints::openai()
    };
    ChatGpt::new(store, dead)
}

fn with(endpoints: Endpoints, saved: &Account) -> ChatGpt {
    let store = Arc::new(CredentialStore::mock());
    write_parts(&store, &serde_json::to_string(saved).unwrap()).unwrap();
    ChatGpt::new(store, endpoints)
}

#[test]
fn a_record_longer_than_the_windows_limit_is_split_and_replaced_whole() {
    let store = CredentialStore::mock();
    let long = format!("{{\"x\":\"{}\"}}", "a".repeat(6000));
    write_parts(&store, &long).unwrap();
    let (generation, count) = head(&store).unwrap().unwrap();
    assert!(count >= 4);
    for index in 0..count {
        let secret = store.get(&part(generation, index)).unwrap().unwrap();
        assert!(secret.expose().len() <= 2560);
    }
    assert_eq!(read_parts(&store).unwrap().unwrap().as_str(), long);
    write_parts(&store, "{}").unwrap();
    assert_eq!(read_parts(&store).unwrap().unwrap().as_str(), "{}");
    for index in 0..count {
        assert!(store.get(&part(generation, index)).unwrap().is_none());
    }
}

#[test]
fn the_manual_oauth_entry_of_earlier_versions_is_deleted() {
    let store = CredentialStore::mock();
    store.set(LEGACY, "sesion-anterior").unwrap();
    drop_legacy(&store);
    assert!(store.get(LEGACY).unwrap().is_none());
    drop_legacy(&store);
}

#[tokio::test]
async fn the_view_carries_no_secrets_and_welcomes_once() {
    let service = with(
        Endpoints::openai(),
        &account(oauth::now_secs() + 3600, PLAN_SCOPE, "secreto-de-acceso"),
    );
    let seen = service.view().await.unwrap();
    assert!(seen.connected && seen.plan_enabled && seen.registered && seen.show_welcome);
    let json = serde_json::to_string(&seen).unwrap();
    assert!(!json.contains("secreto-de-acceso") && !json.contains("ref-1"));
    assert!(!service.acknowledge().await.unwrap().show_welcome);
    assert_eq!(
        service.access_token().await.unwrap().as_str(),
        "secreto-de-acceso"
    );
}

#[tokio::test]
async fn without_the_plan_permission_nothing_is_sent() {
    let service = with(
        Endpoints::openai(),
        &account(oauth::now_secs() + 3600, "openid", "acc"),
    );
    let seen = service.view().await.unwrap();
    assert!(seen.connected && !seen.plan_enabled && !seen.show_welcome);
    assert_eq!(
        service.access_token().await.unwrap_err(),
        "chatgpt_plan_disabled"
    );
}

#[tokio::test]
async fn simultaneous_requests_refresh_only_once() {
    let (endpoints, seen) = server(
        200,
        r#"{"access_token":"nuevo","refresh_token":"ref-2","expires_in":3600}"#,
    )
    .await;
    let service = with(endpoints, &account(0, PLAN_SCOPE, "viejo"));
    let (first, second) = tokio::join!(service.access_token(), service.access_token());
    assert_eq!(first.unwrap().as_str(), "nuevo");
    assert_eq!(second.unwrap().as_str(), "nuevo");
    assert_eq!(seen.lock().unwrap().len(), 1);
    let stored = read_parts(&service.credentials).unwrap().unwrap();
    assert!(stored.contains("ref-2") && !stored.contains("ref-1"));
}

#[tokio::test]
async fn a_dead_refresh_token_signs_out_and_a_passing_failure_does_not() {
    let (endpoints, _) = server(400, r#"{"error":"invalid_grant"}"#).await;
    let service = with(endpoints, &account(0, PLAN_SCOPE, "viejo"));
    assert_eq!(
        service.access_token().await.unwrap_err(),
        "chatgpt_signed_out"
    );
    let seen = service.view().await.unwrap();
    assert!(!seen.connected && seen.registered);

    let (endpoints, _) = server(503, "").await;
    let service = with(endpoints.clone(), &account(0, PLAN_SCOPE, "viejo"));
    assert_eq!(
        service.access_token().await.unwrap_err(),
        "chatgpt_unavailable"
    );
    assert!(service.view().await.unwrap().connected);
    // Todavía no venció del todo: se usa mientras tanto.
    let service = with(
        endpoints,
        &account(oauth::now_secs() + 30, PLAN_SCOPE, "casi"),
    );
    assert_eq!(service.access_token().await.unwrap().as_str(), "casi");
}

#[tokio::test]
async fn a_rejected_token_is_checked_against_the_refresh_token() {
    let (endpoints, seen) = server(400, r#"{"error":"invalid_grant"}"#).await;
    let service = with(
        endpoints,
        &account(oauth::now_secs() + 3600, PLAN_SCOPE, "revocado"),
    );
    service.rejected().await;
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(!service.view().await.unwrap().connected);
}

#[tokio::test]
async fn signing_out_revokes_and_says_when_it_could_not() {
    for (status, unconfirmed) in [(200, false), (400, true)] {
        let (endpoints, seen) = server(status, "").await;
        let service = with(
            endpoints,
            &account(oauth::now_secs() + 3600, PLAN_SCOPE, "acc"),
        );
        let out = service.sign_out().await.unwrap();
        assert!(!out.connected && out.registered);
        assert_eq!(out.revocation_unconfirmed, unconfirmed);
        assert!(seen.lock().unwrap()[0].contains("token=ref-1"));
        let stored = read_parts(&service.credentials).unwrap().unwrap();
        assert!(!stored.contains("ref-1") && stored.contains("oaiapp_1"));
    }
}

#[tokio::test]
async fn cancelling_or_failing_to_open_the_browser_keeps_what_was_there() {
    let store = Arc::new(CredentialStore::mock());
    let service = signed_in(store, "acc");
    assert_eq!(
        service.sign_in(false, |_| false).await.unwrap_err(),
        "browser"
    );
    let cancelled = service
        .sign_in(false, |url| {
            assert!(url.contains("client_id=oaiapp_1") && url.contains("ext_agent_host_id="));
            service.cancel();
            true
        })
        .await;
    assert_eq!(cancelled.unwrap_err(), "cancelled");
    assert_eq!(service.access_token().await.unwrap().as_str(), "acc");
    let host = service.host_id().await.unwrap();
    assert_eq!(service.host_id().await.unwrap(), host);
}

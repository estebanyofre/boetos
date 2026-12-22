use std::sync::{Arc, Mutex};

use aws_lc_rs::{
    rand::SystemRandom,
    rsa::{KeyPair, KeySize},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};
use serde_json::json;

use super::*;

/// Respuestas preparadas: ruta, estado y cuerpo.
type Replies = Arc<Mutex<Vec<(&'static str, u16, String)>>>;

/// Servidor de identidad simulado: contesta por ruta y guarda los pedidos.
struct Fake {
    endpoints: Endpoints,
    seen: Arc<Mutex<Vec<String>>>,
    replies: Replies,
}

impl Fake {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let replies = Replies::default();
        let (log, table) = (Arc::clone(&seen), Arc::clone(&replies));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = vec![0u8; 16 * 1024];
                let mut used = 0;
                loop {
                    let n = socket.read(&mut buffer[used..]).await.unwrap_or(0);
                    used += n;
                    let text = String::from_utf8_lossy(&buffer[..used]).to_ascii_lowercase();
                    let complete = text.find("\r\n\r\n").is_some_and(|split| {
                        let length = text
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: "))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        used >= split + 4 + length
                    });
                    if complete || n == 0 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&buffer[..used]).into_owned();
                let (status, body) = table
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(path, ..)| request.split_whitespace().nth(1) == Some(path))
                    .map_or((404, String::new()), |(_, status, body)| {
                        (*status, body.clone())
                    });
                log.lock().unwrap().push(request);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        Self {
            endpoints: Endpoints {
                issuer: base.clone(),
                authorize: format!("{base}/authorize"),
                token: format!("{base}/token"),
                revoke: format!("{base}/revoke"),
                jwks: format!("{base}/jwks"),
            },
            seen,
            replies,
        }
    }

    fn reply(&self, path: &'static str, status: u16, body: String) {
        let mut replies = self.replies.lock().unwrap();
        replies.retain(|(known, ..)| *known != path);
        replies.push((path, status, body));
    }

    fn last(&self) -> String {
        self.seen.lock().unwrap().last().cloned().unwrap()
    }
}

struct Signer(KeyPair);

impl Signer {
    fn new() -> Self {
        Self(KeyPair::generate(KeySize::Rsa2048).unwrap())
    }

    fn jwks(&self) -> String {
        let public = self.0.public_key();
        let encode = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        let n = public.modulus().big_endian_without_leading_zero();
        let e = public.exponent().big_endian_without_leading_zero();
        json!({"keys": [{"kty": "RSA", "kid": "k1", "alg": "RS256", "n": encode(n), "e": encode(e)}]})
            .to_string()
    }

    fn token(&self, claims: &Value) -> String {
        let encode = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let input = format!(
            "{}.{}",
            encode(&json!({"alg": "RS256", "kid": "k1"})),
            encode(claims)
        );
        let mut signature = vec![0; self.0.public_modulus_len()];
        self.0
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                input.as_bytes(),
                &mut signature,
            )
            .unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

fn params(url: &Url) -> std::collections::HashMap<String, String> {
    url.query_pairs().into_owned().collect()
}

fn claims(fake: &Fake, attempt: &Attempt) -> Value {
    json!({"iss": fake.endpoints.issuer, "aud": "oaiapp_1", "sub": "user-1",
           "email": "p@example.com", "nonce": attempt.nonce, "exp": now_secs() + 600})
}

fn token_body(id_token: &str, scope: &str) -> String {
    json!({"access_token": "acc", "refresh_token": "ref", "id_token": id_token,
           "scope": scope, "expires_in": 3600})
    .to_string()
}

fn known() -> Registration {
    Registration {
        client_id: "oaiapp_1".into(),
        subject: "user-1".into(),
        email: Some("p@example.com".into()),
        id_token_hint: Some("viejo".into()),
        ask_consent: false,
    }
}

#[tokio::test]
async fn first_sign_in_registers_and_a_later_one_reuses_the_client() {
    let endpoints = Endpoints::openai();
    let first = begin(&endpoints, "urn:uuid:h", None, 9).unwrap();
    let q = params(&first.url);
    assert_eq!(q["client_id"], "dynamic_agent_client");
    assert_eq!(q["agent_name_hint"], "Boetos");
    assert_eq!(q["ext_agent_host_id"], "urn:uuid:h");
    assert_eq!(q["redirect_uri"], "http://127.0.0.1:9/auth/callback");
    assert_eq!(q["resource"], RESOURCE);
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"], challenge(&first.verifier));
    assert!(q["scope"].split(' ').any(|s| s == PLAN_SCOPE));
    assert!((43..=128).contains(&first.verifier.len()));

    let again = begin(&endpoints, "urn:uuid:h", Some(known()), 10).unwrap();
    let q = params(&again.url);
    assert_eq!(q["client_id"], "oaiapp_1");
    assert_eq!(q["id_token_hint"], "viejo");
    assert_eq!(q["login_hint"], "p@example.com");
    assert!(!q.contains_key("agent_name_hint"));
    assert!(!q.contains_key("prompt"));
    let denied = Registration {
        ask_consent: true,
        id_token_hint: Some("x".repeat(3000)),
        ..known()
    };
    let retry = begin(&endpoints, "urn:uuid:h", Some(denied), 11).unwrap();
    let q = params(&retry.url);
    assert_eq!(q["prompt"], "consent");
    assert!(!q.contains_key("id_token_hint"), "no cabe en la URL");
    assert_ne!(again.state, first.state);
}

async fn visit(port: u16, query: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream
        .write_all(format!("GET /auth/callback?{query} HTTP/1.1\r\nhost: x\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn the_callback_is_checked_before_using_it() {
    let endpoints = Endpoints::openai();
    let (listener, port) = bind_loopback().await.unwrap();
    let attempt = begin(&endpoints, "h", None, port).unwrap();
    let cancel = CancellationToken::new();
    let state = attempt.state.clone();
    for (query, expected) in [
        (
            "code=c&state=otro".to_owned(),
            Err(OAuthError::StateMismatch),
        ),
        (
            format!("code=c&state={state}&iss=https%3A%2F%2Fotro.example"),
            Err(OAuthError::StateMismatch),
        ),
        (
            format!("error=access_denied&state={state}"),
            Err(OAuthError::Denied),
        ),
        (
            format!("code=el-codigo&state={state}&client_id=oaiapp_1"),
            Ok(Callback {
                code: "el-codigo".into(),
                client_id: Some("oaiapp_1".into()),
            }),
        ),
    ] {
        let wait = wait_for_callback(
            &listener,
            &endpoints,
            &attempt,
            Duration::from_secs(5),
            &cancel,
        );
        let (result, _) = tokio::join!(wait, visit(port, &query));
        assert_eq!(result, expected, "{query}");
    }
    let late = wait_for_callback(
        &listener,
        &endpoints,
        &attempt,
        Duration::from_millis(50),
        &cancel,
    )
    .await;
    assert_eq!(late, Err(OAuthError::Denied));
    cancel.cancel();
    let stopped = wait_for_callback(
        &listener,
        &endpoints,
        &attempt,
        Duration::from_secs(5),
        &cancel,
    )
    .await;
    assert_eq!(stopped, Err(OAuthError::Cancelled));
}

fn callback(client_id: Option<&str>) -> Callback {
    Callback {
        code: "el-codigo".into(),
        client_id: client_id.map(str::to_owned),
    }
}

#[tokio::test]
async fn a_verified_session_is_returned_with_its_identity_and_scopes() {
    let fake = Fake::start().await;
    let signer = Signer::new();
    let attempt = begin(&fake.endpoints, "h", None, 9).unwrap();
    fake.reply("/jwks", 200, signer.jwks());
    let id_token = signer.token(&claims(&fake, &attempt));
    fake.reply(
        "/token",
        200,
        token_body(&id_token, "openid chatgpt.tokens.use.direct"),
    );
    let session = complete(&fake.endpoints, &attempt, callback(Some("oaiapp_1")))
        .await
        .unwrap();
    assert_eq!(session.client_id, "oaiapp_1");
    assert_eq!(session.identity.subject, "user-1");
    assert!(session.tokens.plan_granted());
    assert!(!format!("{session:?}").contains("acc\""));
    let sent = fake
        .seen
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.starts_with("POST /token"))
        .cloned()
        .unwrap();
    for part in [
        "grant_type=authorization_code",
        "client_id=oaiapp_1",
        "code=el-codigo",
        &format!("code_verifier={}", attempt.verifier),
        "resource=https%3A%2F%2Fapi.openai.com%2Fv1",
    ] {
        assert!(sent.contains(part), "{part} en {sent}");
    }
    assert!(!sent.contains("client_secret"));

    // Sin el permiso del plan la sesión vale, pero lo declara.
    fake.reply("/token", 200, token_body(&id_token, "openid email"));
    let session = complete(&fake.endpoints, &attempt, callback(Some("oaiapp_1")))
        .await
        .unwrap();
    assert!(!session.tokens.plan_granted());
}

#[tokio::test]
async fn an_invalid_identity_or_client_is_rejected() {
    let fake = Fake::start().await;
    let signer = Signer::new();
    fake.reply("/jwks", 200, signer.jwks());
    let attempt = begin(&fake.endpoints, "h", None, 9).unwrap();
    let good = claims(&fake, &attempt);
    let other_key = Signer::new();
    let changed = |field: &str, value: Value| {
        let mut claims = good.clone();
        claims[field] = value;
        signer.token(&claims)
    };
    for (case, token) in [
        ("firma", other_key.token(&good)),
        ("audiencia", changed("aud", json!("oaiapp_2"))),
        ("nonce", changed("nonce", json!("otro"))),
        ("emisor", changed("iss", json!("https://otro.example"))),
        ("vencido", changed("exp", json!(now_secs() - 3600))),
        ("sin sujeto", changed("sub", json!(""))),
        ("forma", "no-es-un-jwt".into()),
    ] {
        fake.reply("/token", 200, token_body(&token, PLAN_SCOPE));
        let result = complete(&fake.endpoints, &attempt, callback(Some("oaiapp_1"))).await;
        assert_eq!(result.unwrap_err(), OAuthError::InvalidIdToken, "{case}");
    }
    for issued in [None, Some("dynamic_agent_client")] {
        let result = complete(&fake.endpoints, &attempt, callback(issued)).await;
        assert_eq!(result.unwrap_err(), OAuthError::Exchange, "{issued:?}");
    }

    let again = begin(&fake.endpoints, "h", Some(known()), 9).unwrap();
    let result = complete(&fake.endpoints, &again, callback(Some("oaiapp_otro"))).await;
    assert_eq!(result.unwrap_err(), OAuthError::Exchange);
    let mut someone_else = claims(&fake, &again);
    someone_else["sub"] = json!("user-2");
    fake.reply(
        "/token",
        200,
        token_body(&signer.token(&someone_else), PLAN_SCOPE),
    );
    let result = complete(&fake.endpoints, &again, callback(None)).await;
    assert_eq!(result.unwrap_err(), OAuthError::OtherAccount);
}

fn old() -> Tokens {
    Tokens {
        access_token: "viejo".into(),
        refresh_token: Some("ref-1".into()),
        id_token: "id".into(),
        scopes: vec![PLAN_SCOPE.into()],
        expires_at: 0,
    }
}

#[tokio::test]
async fn refreshing_rotates_the_token_and_tells_apart_the_failures() {
    let fake = Fake::start().await;
    fake.reply(
        "/token",
        200,
        r#"{"access_token":"nuevo","refresh_token":"ref-2","expires_in":3600}"#.into(),
    );
    let fresh = refresh(&fake.endpoints, "oaiapp_1", &old()).await.unwrap();
    assert_eq!(fresh.access_token, "nuevo");
    assert_eq!(fresh.refresh_token.as_deref(), Some("ref-2"));
    assert!(fresh.plan_granted() && !fresh.is_stale(now_secs()));
    let sent = fake.last();
    assert!(
        sent.contains("grant_type=refresh_token&client_id=oaiapp_1&refresh_token=ref-1"),
        "{sent}"
    );
    assert!(!sent.contains("scope="));
    for (status, body, expected) in [
        (
            400,
            r#"{"error":"invalid_grant"}"#,
            OAuthError::SessionEnded,
        ),
        (
            401,
            r#"{"error":{"code":"refresh_token_reused"}}"#,
            OAuthError::SessionEnded,
        ),
        (400, r#"{"error":"invalid_client"}"#, OAuthError::Exchange),
        (503, "", OAuthError::Exchange),
    ] {
        fake.reply("/token", status, body.into());
        let result = refresh(&fake.endpoints, "oaiapp_1", &old()).await;
        assert_eq!(result.unwrap_err(), expected, "{status} {body}");
    }
}

#[tokio::test]
async fn revocation_is_confirmed_only_by_a_200() {
    let fake = Fake::start().await;
    fake.reply("/revoke", 200, String::new());
    assert!(revoke(&fake.endpoints, "oaiapp_1", "ref-1").await);
    let sent = fake.last();
    assert!(
        sent.contains("token=ref-1&token_type_hint=refresh_token&client_id=oaiapp_1"),
        "{sent}"
    );
    fake.reply("/revoke", 503, String::new());
    let before = fake.seen.lock().unwrap().len();
    assert!(!revoke(&fake.endpoints, "oaiapp_1", "ref-1").await);
    assert_eq!(fake.seen.lock().unwrap().len() - before, 3, "reintenta");
}

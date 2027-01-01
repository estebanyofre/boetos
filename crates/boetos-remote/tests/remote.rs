//! Dos extremos reales sobre loopback: sin relay, sin directorio y sin red externa.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use boetos_remote::{
    ChatCursor, ChatSummary, Client, ClientError, Device, DeviceStore, MessagePage, Network, Offer,
    Overview, PairingStatus, Progress, ProjectSummary, Reminder, RemoteHost, RemoteMessage,
    RemoteMessageStatus, Route, Server, ThemeSummary, new_secret, pairing_code,
};
use tokio::sync::{Notify, mpsc};

const REQUEST_ID: &str = "d1bff38b-7f0f-45b3-aced-48992f871e4c";

fn message(chat: &str, role: &str, content: &str) -> RemoteMessage {
    RemoteMessage {
        id: format!("{role}-{content}"),
        chat: chat.into(),
        role: role.into(),
        content: content.into(),
        ordinal: 1,
        status: RemoteMessageStatus::Complete,
        error_code: None,
    }
}

#[derive(Default)]
struct Host {
    received: Mutex<Vec<String>>,
    /// Lo que decidió el celular: (chat, tarjeta, decisión).
    decided: Mutex<Vec<(String, String, String)>>,
    /// Si está puesto, la respuesta espera este aviso después de aceptar el mensaje.
    hold: Option<Arc<Notify>>,
    finished: Arc<Notify>,
    /// Aparatos que la PC mandó detener.
    forgotten: Mutex<Vec<String>>,
    /// Rutas avisadas: (aparato, ruta).
    routes: Mutex<Vec<(String, Route)>>,
    replying: AtomicBool,
}

#[async_trait]
impl RemoteHost for Host {
    /// Dos páginas de un chat cada una, para comprobar que el cursor viaja.
    async fn chats(&self, after: Option<ChatCursor>) -> Result<Overview, String> {
        let first = after.is_none();
        Ok(Overview {
            chats: vec![ChatSummary {
                id: if first { "c1" } else { "c2" }.into(),
                title: "Uno".into(),
                approval: "semi_automatic".into(),
                project: String::new(),
            }],
            projects: vec![ProjectSummary {
                id: "p1".into(),
                name: "Pro".into(),
            }],
            default_approval: "semi_automatic".into(),
            next: first.then(|| ChatCursor {
                activity: 1,
                created_at: "2026-01-01".into(),
                id: "c1".into(),
            }),
            responding: if self.replying.load(Ordering::Relaxed) {
                vec!["c1".into()]
            } else {
                vec![]
            },
        })
    }

    async fn theme(&self) -> Result<ThemeSummary, String> {
        Ok(ThemeSummary {
            id: "rosa".into(),
            palette: [("base".to_owned(), "#000000".to_owned())].into(),
            greeting: Default::default(),
            svg: Some("<svg/>".into()),
        })
    }

    async fn remove_reminder(&self, id: u32) -> Result<(), String> {
        if id == 1 {
            Ok(())
        } else {
            Err("not_found".into())
        }
    }

    async fn reminders(&self) -> Result<Vec<Reminder>, String> {
        Ok(vec![Reminder {
            id: 1,
            text: "Trámite".into(),
            at: 2_000_000_000,
            lost: false,
        }])
    }

    async fn create(
        &self,
        _device: &str,
        title: String,
        approval: String,
        project: String,
    ) -> Result<ChatSummary, String> {
        Ok(ChatSummary {
            id: "nuevo".into(),
            title: title.trim().into(),
            approval,
            project,
        })
    }

    async fn configure(
        &self,
        _device: &str,
        chat: &str,
        approval: Option<String>,
        project: Option<String>,
    ) -> Result<ChatSummary, String> {
        if chat != "c1" && chat != "nuevo" {
            return Err("not_found".into());
        }
        Ok(ChatSummary {
            id: chat.into(),
            title: "Uno".into(),
            approval: approval.unwrap_or_else(|| "semi_automatic".into()),
            project: project.unwrap_or_default(),
        })
    }

    /// Modela una página reciente, otra anterior y el incremento tras responder en la PC.
    async fn messages(
        &self,
        chat: &str,
        before: Option<u32>,
        after: Option<u32>,
    ) -> Result<MessagePage, String> {
        if chat != "c1" && chat != "nuevo" {
            return Err("not_found".into());
        }
        let responding = self.replying.load(Ordering::Relaxed);
        let mut current = message(chat, "user", "hola");
        current.ordinal = 2;
        let messages = if before == Some(2) {
            vec![message(chat, "user", "anterior")]
        } else if after == Some(2) && !responding {
            let mut reply = message(chat, "assistant", "respuesta de la PC");
            reply.ordinal = 3;
            vec![reply]
        } else if after.is_some() {
            vec![]
        } else {
            vec![current]
        };
        Ok(MessagePage {
            messages,
            more: before.is_none() && after.is_none(),
            responding,
        })
    }

    /// Confirma el UUID recibido y simula una respuesta larga sin un proveedor real.
    async fn send(
        &self,
        _device: String,
        chat: String,
        text: String,
        request_id: String,
        _images: Vec<String>,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        assert_eq!(request_id, REQUEST_ID);
        let _ = progress.send(Progress::Accepted(message(&chat, "user", &text)));
        if let Some(hold) = &self.hold {
            hold.notified().await;
        }
        self.received.lock().unwrap().push(text);
        for piece in ["bue", "nas"] {
            let _ = progress.send(Progress::Text(piece.into()));
        }
        self.finished.notify_one();
        Ok(message(&chat, "assistant", "buenas"))
    }

    async fn resolve(
        &self,
        _device: String,
        chat: String,
        card: String,
        decision: String,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String> {
        // Como la PC: «siempre» y lo que pide datos se decide en la computadora.
        if decision == "always" || chat != "c1" {
            return Err("on_computer".into());
        }
        self.decided
            .lock()
            .unwrap()
            .push((chat.clone(), card, decision.clone()));
        let _ = progress.send(Progress::Accepted(message(&chat, "user", &decision)));
        Ok(message(&chat, "assistant", "siguió"))
    }

    /// Simula detener la respuesta que había empezado en la PC.
    async fn cancel(&self, _chat: &str) -> Result<(), String> {
        self.replying.store(false, Ordering::Relaxed);
        Ok(())
    }

    async fn goal(
        &self,
        _device: &str,
        chat: &str,
        action: Option<&str>,
    ) -> Result<Option<boetos_remote::GoalSummary>, String> {
        Ok((chat == "c1").then(|| boetos_remote::GoalSummary {
            text: "terminar".into(),
            state: if action == Some("pause") {
                "paused"
            } else {
                "active"
            }
            .into(),
            turns: 1,
            max_turns: 10,
            note: String::new(),
        }))
    }

    fn changed(&self) {}

    fn paired(&self, _device: &str) {}

    fn forgotten(&self, device: &str) {
        self.forgotten.lock().unwrap().push(device.into());
    }

    fn route(&self, device: &str, route: Route) {
        self.routes.lock().unwrap().push((device.into(), route));
    }
}

#[derive(Default)]
struct Store(Mutex<Vec<Device>>);

impl DeviceStore for Store {
    fn save(&self, devices: &[Device]) -> Result<(), String> {
        *self.0.lock().unwrap() = devices.to_vec();
        Ok(())
    }
}

async fn server(host: Arc<Host>, store: Arc<Store>) -> Server {
    Server::start(&new_secret(), Network::Loopback, host, store, Vec::new())
        .await
        .unwrap()
}

async fn client(secret: &[u8; 32], payload: &str) -> Client {
    Client::new(secret, Network::Loopback, Offer::parse(payload).unwrap())
        .await
        .unwrap()
}

async fn waiting_code(server: &Server) -> String {
    for _ in 0..500 {
        if let PairingStatus::Confirm { code, .. } = server.pairing() {
            return code;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nadie pidió vincularse");
}

/// Vincula un celular nuevo confirmando su código.
async fn paired(server: &Server) -> (Client, [u8; 32], String) {
    let secret = new_secret();
    let payload = server.offer().await.unwrap();
    let phone = client(&secret, &payload).await;
    let expected = pairing_code(&Offer::parse(&payload).unwrap(), &secret);
    let (result, ()) = tokio::join!(phone.pair("Teléfono"), async {
        let code = waiting_code(server).await;
        assert_eq!(code, expected, "las dos pantallas muestran lo mismo");
        assert!(server.confirm(&code, true));
    });
    result.unwrap();
    (phone, secret, payload)
}

#[tokio::test]
/// Las páginas llevan sus cursores y el móvil puede observar y detener trabajo de la PC.
async fn pages_carry_activity_and_cancel_a_reply_started_on_the_computer() {
    let host = Arc::new(Host::default());
    host.replying.store(true, Ordering::Relaxed);
    let server = server(host, Arc::new(Store::default())).await;
    let (phone, _, _) = paired(&server).await;
    let first = phone.chats(None).await.unwrap();
    assert_eq!(first.responding, ["c1"]);
    let second = phone.chats(first.next).await.unwrap();
    assert_eq!(second.chats[0].id, "c2");
    assert!(second.next.is_none());

    let latest = phone.messages("c1", None, None).await.unwrap();
    assert!(latest.more && latest.responding);
    let earlier = phone
        .messages("c1", Some(latest.messages[0].ordinal), None)
        .await
        .unwrap();
    assert_eq!(earlier.messages[0].content, "anterior");
    assert!(!earlier.more);
    let active = phone.messages("c1", None, Some(2)).await.unwrap();
    assert!(active.responding && active.messages.is_empty());
    phone.cancel("c1").await.unwrap();
    let final_page = phone.messages("c1", None, Some(2)).await.unwrap();
    assert!(!final_page.responding);
    assert_eq!(final_page.messages[0].content, "respuesta de la PC");
}

/// Endpoint crudo de prueba: permite controlar pausas dentro de una misma trama.
async fn wire_endpoint(secret: &[u8; 32], alpns: Vec<Vec<u8>>) -> iroh::Endpoint {
    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .secret_key(iroh::SecretKey::from_bytes(secret))
        .alpns(alpns)
        .bind()
        .await
        .unwrap()
}

/// Fabrica la oferta local sin habilitar vinculación para el servidor crudo.
async fn wire_phone(endpoint: &iroh::Endpoint) -> Client {
    let payload =
        serde_json::to_vec(&serde_json::json!({ "addr": endpoint.addr(), "token": "test" }))
            .unwrap();
    let qr = format!(
        "boetos-pair:1:{}",
        data_encoding::BASE64URL_NOPAD.encode(&payload)
    );
    client(&new_secret(), &qr).await
}

/// Acepta un flujo y drena el pedido de lectura para que el otro extremo pueda seguir escribiendo.
async fn read_wire_request(connection: &iroh::endpoint::Connection) -> iroh::endpoint::SendStream {
    let (send, mut receive) = connection.accept_bi().await.unwrap();
    receive.read_to_end(4096).await.unwrap();
    send
}

/// Responde con la misma página vacía, dejando `pause` entre trozos de su JSON.
async fn wire_page(mut send: iroh::endpoint::SendStream, pause: Duration) {
    let payload = br#"{"is":"chats","chats":[],"projects":[],"default_approval":"manual","next":null,"responding":[]}"#;
    send.write_all(&(payload.len() as u32).to_be_bytes())
        .await
        .unwrap();
    for part in payload.chunks(payload.len().div_ceil(3)) {
        tokio::time::sleep(pause).await;
        send.write_all(part).await.unwrap();
    }
    send.finish().unwrap();
    send.stopped().await.unwrap();
}

#[tokio::test]
/// Una respuesta cuyo total supera seis segundos no se reenvía si cada parte sigue llegando.
async fn a_slow_frame_keeps_making_progress() {
    let endpoint = wire_endpoint(&new_secret(), vec![b"boetos/remote/5".to_vec()]).await;
    let phone = wire_phone(&endpoint).await;
    let ((), slow) = tokio::join!(
        async {
            let connection = endpoint.accept().await.unwrap().await.unwrap();
            wire_page(read_wire_request(&connection).await, Duration::ZERO).await;
            wire_page(
                read_wire_request(&connection).await,
                Duration::from_millis(2400),
            )
            .await;
        },
        async {
            phone.chats(None).await.unwrap();
            tokio::time::timeout(Duration::from_secs(15), phone.chats(None))
                .await
                .unwrap()
        }
    );
    assert!(slow.is_ok(), "{slow:?}");
}

#[tokio::test]
/// Un cuerpo que deja de avanzar suelta la conexión anterior y reintenta por otro flujo.
async fn a_stalled_frame_reconnects_without_waiting_for_the_peer_to_close() {
    let endpoint = wire_endpoint(&new_secret(), vec![b"boetos/remote/5".to_vec()]).await;
    let phone = wire_phone(&endpoint).await;
    let ((), recovered) = tokio::join!(
        async {
            let connection = endpoint.accept().await.unwrap().await.unwrap();
            wire_page(read_wire_request(&connection).await, Duration::ZERO).await;
            let mut stalled = read_wire_request(&connection).await;
            stalled.write_all(&100u32.to_be_bytes()).await.unwrap();
            stalled.write_all(b"{").await.unwrap();
            let next = tokio::time::timeout(Duration::from_secs(12), endpoint.accept())
                .await
                .unwrap()
                .unwrap()
                .await
                .unwrap();
            wire_page(read_wire_request(&next).await, Duration::ZERO).await;
            drop(stalled);
        },
        async {
            phone.chats(None).await.unwrap();
            tokio::time::timeout(Duration::from_secs(13), phone.chats(None))
                .await
                .unwrap()
        }
    );
    assert!(recovered.is_ok(), "{recovered:?}");
}

#[tokio::test]
/// El APK viejo puede leer el aviso de incompatibilidad, pero no obtiene ningún chat.
async fn old_alpns_receive_a_version_error_in_the_old_format() {
    let server = server(Arc::new(Host::default()), Arc::new(Store::default())).await;
    let (_, secret, payload) = paired(&server).await;
    let offer = serde_json::to_value(Offer::parse(&payload).unwrap()).unwrap();
    let addr: iroh::EndpointAddr = serde_json::from_value(offer["addr"].clone()).unwrap();
    let old_phone = wire_endpoint(&secret, vec![]).await;
    for version in [b"boetos/remote/2", b"boetos/remote/3", b"boetos/remote/4"] {
        let connection = old_phone.connect(addr.clone(), version).await.unwrap();
        let (mut send, mut receive) = connection.open_bi().await.unwrap();
        let request = br#"{"op":"chats"}"#;
        send.write_all(&(request.len() as u32).to_be_bytes())
            .await
            .unwrap();
        send.write_all(request).await.unwrap();
        send.finish().unwrap();
        let raw = receive.read_to_end(1024).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&raw[4..]).unwrap();
        assert_eq!(reply["is"], "error");
        assert!(reply["code"].as_str().unwrap().contains("incompatible"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_phone_reads_and_writes() {
    let (host, store) = (Arc::new(Host::default()), Arc::new(Store::default()));
    let server = server(host.clone(), store.clone()).await;
    let (phone, _, _) = paired(&server).await;
    assert_eq!(store.0.lock().unwrap()[0].name, "Teléfono");
    assert_eq!(server.devices().len(), 1);
    assert_eq!(server.pairing(), PairingStatus::Idle);

    let theme = phone.theme().await.unwrap();
    assert_eq!(
        (theme.id.as_str(), theme.svg.as_deref()),
        ("rosa", Some("<svg/>"))
    );
    assert_eq!(theme.palette["base"], "#000000");
    assert_eq!(phone.reminders().await.unwrap()[0].text, "Trámite");
    phone.remove_reminder(1).await.unwrap();
    assert!(phone.remove_reminder(2).await.is_err());
    let overview = phone.chats(None).await.unwrap();
    assert_eq!(overview.chats[0].title, "Uno");
    assert_eq!(
        (
            overview.projects[0].name.as_str(),
            overview.default_approval.as_str()
        ),
        ("Pro", "semi_automatic")
    );
    assert_eq!(
        phone.messages("c1", None, None).await.unwrap().messages[0].content,
        "hola"
    );
    assert_eq!(
        phone.messages("otro", None, None).await.unwrap_err(),
        ClientError::Refused("not_found".into())
    );
    let mut seen = Vec::new();
    let reply = phone
        .send("c1", "buen día", REQUEST_ID, Vec::new(), |progress| {
            seen.push(match progress {
                Progress::Accepted(message) => message.content,
                Progress::Text(text) => text,
            });
        })
        .await
        .unwrap();
    assert_eq!(seen, ["buen día", "bue", "nas"]);
    assert_eq!(reply.content, "buenas");
    phone.cancel("c1").await.unwrap();
    for text in [" ", &"x".repeat(boetos_remote::MAX_TEXT_BYTES + 1)] {
        assert_eq!(
            phone
                .send("c1", text, REQUEST_ID, Vec::new(), |_| {})
                .await
                .unwrap_err(),
            ClientError::Refused("invalid_input".into())
        );
    }
    // Solo imágenes se admite; más de cuatro, o demasiado grandes, no llegan a la PC.
    let image = || "QUJD".to_owned();
    phone
        .send("c1", "", REQUEST_ID, vec![image()], |_| {})
        .await
        .unwrap();
    for images in [
        vec![image(); boetos_remote::MAX_SEND_IMAGES + 1],
        vec!["A".repeat(boetos_remote::MAX_SEND_IMAGE_CHARS + 1)],
    ] {
        assert_eq!(
            phone
                .send("c1", "", REQUEST_ID, images, |_| {})
                .await
                .unwrap_err(),
            ClientError::Refused("invalid_input".into())
        );
    }
    phone.close().await;
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_creates_configures_and_decides_cards() {
    let (host, store) = (Arc::new(Host::default()), Arc::new(Store::default()));
    let server = server(host.clone(), store).await;
    let (phone, _, _) = paired(&server).await;

    let created = phone.create("  Notas ", "automatic", "p1").await.unwrap();
    assert_eq!(
        (
            created.id.as_str(),
            created.title.as_str(),
            created.approval.as_str(),
            created.project.as_str()
        ),
        ("nuevo", "Notas", "automatic", "p1")
    );
    let changed = phone
        .configure("nuevo", Some("manual"), Some(""))
        .await
        .unwrap();
    assert_eq!(
        (changed.approval.as_str(), changed.project.as_str()),
        ("manual", "")
    );
    assert_eq!(
        phone.configure("otro", None, None).await.unwrap_err(),
        ClientError::Refused("not_found".into())
    );

    let reply = phone.resolve("c1", "pa-1", "once", |_| {}).await.unwrap();
    assert_eq!(reply.content, "siguió");
    assert_eq!(
        phone
            .resolve("c1", "pa-1", "always", |_| {})
            .await
            .unwrap_err(),
        ClientError::Refused("on_computer".into())
    );
    assert_eq!(
        *host.decided.lock().unwrap(),
        [("c1".to_owned(), "pa-1".into(), "once".into())]
    );
    phone.close().await;
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unpaired_key_gets_nothing_and_a_qr_is_used_once() {
    let (host, store) = (Arc::new(Host::default()), Arc::new(Store::default()));
    let server = server(host, store.clone()).await;
    let (first, _, payload) = paired(&server).await;

    // Otro aparato con el mismo QR, ya gastado.
    let intruder = client(&new_secret(), &payload).await;
    assert!(intruder.pair("Intruso").await.is_err());
    assert!(intruder.chats(None).await.is_err());

    // Con un QR a la vista, un desconocido tampoco puede pedir otra cosa que vincularse.
    let fresh = server.offer().await.unwrap();
    let stranger = client(&new_secret(), &fresh).await;
    assert!(stranger.chats(None).await.is_err());
    assert_eq!(store.0.lock().unwrap().len(), 1);
    first.close().await;
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_or_wrong_code_pairs_nothing() {
    let (host, store) = (Arc::new(Host::default()), Arc::new(Store::default()));
    let server = server(host, store.clone()).await;
    let phone = client(&new_secret(), &server.offer().await.unwrap()).await;
    let (result, ()) = tokio::join!(phone.pair("Teléfono"), async {
        let code = waiting_code(&server).await;
        assert!(!server.confirm("no-es", true));
        assert!(server.confirm(&code, false));
    });
    assert_eq!(
        result.unwrap_err(),
        ClientError::Refused("pairing_rejected".into())
    );
    assert!(store.0.lock().unwrap().is_empty());
    assert!(phone.chats(None).await.is_err());
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forgetting_a_phone_cuts_its_access() {
    let (host, store) = (Arc::new(Host::default()), Arc::new(Store::default()));
    let server = server(host, store.clone()).await;
    let (phone, _, _) = paired(&server).await;
    phone.chats(None).await.unwrap();
    let id = server.devices()[0].id.clone();
    server.forget(&id).unwrap();
    assert!(store.0.lock().unwrap().is_empty());
    for _ in 0..2 {
        assert_eq!(phone.chats(None).await.unwrap_err(), ClientError::Unlinked);
    }
    assert_eq!(
        phone
            .send("c1", "hola", REQUEST_ID, Vec::new(), |_| {})
            .await
            .unwrap_err(),
        ClientError::Unlinked
    );
    phone.close().await;
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_forgetting_stops_what_a_phone_left_running() {
    let hold = Arc::new(Notify::new());
    let host = Arc::new(Host {
        hold: Some(hold.clone()),
        ..Host::default()
    });
    let server = server(host.clone(), Arc::new(Store::default())).await;
    let (phone, _, _) = paired(&server).await;
    let id = server.devices()[0].id.clone();
    let (accepted, mut started) = mpsc::unbounded_channel();
    let phone = Arc::new(phone);
    let sending = tokio::spawn({
        let phone = Arc::clone(&phone);
        async move {
            let _ = phone
                .send("c1", "tarea larga", REQUEST_ID, Vec::new(), move |_| {
                    let _ = accepted.send(());
                })
                .await;
        }
    });
    started.recv().await.unwrap();

    // Cortar la conexión con la respuesta en curso no detiene nada.
    phone.close().await;
    sending.await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(host.forgotten.lock().unwrap().is_empty());

    server.forget(&id).unwrap();
    assert_eq!(*host.forgotten.lock().unwrap(), [id]);
    hold.notify_one();
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn both_sides_know_the_route_and_a_closed_computer_is_not_a_forgotten_phone() {
    let host = Arc::new(Host::default());
    let server = server(host.clone(), Arc::new(Store::default())).await;
    let (phone, _, _) = paired(&server).await;
    phone.chats(None).await.unwrap();
    assert_eq!(phone.route().await, Some(Route::Direct));
    for _ in 0..500 {
        if !host.routes.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let id = server.devices()[0].id.clone();
    assert_eq!(
        *host.routes.lock().unwrap(),
        [(id[..8].to_owned(), Route::Direct)]
    );
    server.shutdown().await;
    let after = tokio::time::timeout(Duration::from_secs(60), phone.chats(None)).await;
    assert!(!matches!(after, Ok(Err(ClientError::Unlinked) | Ok(_))));
    phone.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reply_finishes_even_if_the_phone_leaves() {
    let hold = Arc::new(Notify::new());
    let host = Arc::new(Host {
        hold: Some(hold.clone()),
        ..Host::default()
    });
    let server = server(host.clone(), Arc::new(Store::default())).await;
    let (phone, _, _) = paired(&server).await;
    let phone = Arc::new(phone);
    let accepted = Arc::new(Notify::new());
    let sending = tokio::spawn({
        let (phone, accepted) = (phone.clone(), accepted.clone());
        async move {
            phone
                .send("c1", "sigue", REQUEST_ID, Vec::new(), |_| {
                    accepted.notify_one()
                })
                .await
        }
    });
    accepted.notified().await;
    sending.abort();
    phone.close().await;
    hold.notify_one();
    tokio::time::timeout(Duration::from_secs(5), host.finished.notified())
        .await
        .expect("la respuesta se completa sin el celular");
    assert_eq!(*host.received.lock().unwrap(), ["sigue"]);
    server.shutdown().await;
}

/// Los relays y el directorio reales de n0. A mano, con internet: `-- --ignored`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "usa internet"]
async fn it_connects_through_the_public_network() {
    let store = Arc::new(Store::default());
    let server = Server::start(
        &new_secret(),
        Network::Internet,
        Arc::new(Host::default()),
        store,
        Vec::new(),
    )
    .await
    .unwrap();
    let secret = new_secret();
    let payload = server.offer().await.expect("hay un relay al alcance");
    let phone = Client::new(&secret, Network::Internet, Offer::parse(&payload).unwrap())
        .await
        .unwrap();
    let (result, ()) = tokio::join!(phone.pair("Prueba"), async {
        assert!(server.confirm(&waiting_code(&server).await, true));
    });
    result.unwrap();
    assert_eq!(phone.chats(None).await.unwrap().chats.len(), 1);
    println!("ruta: {:?}", phone.route().await);
    assert!(phone.route().await.is_some());
    phone.close().await;
    server.shutdown().await;
}

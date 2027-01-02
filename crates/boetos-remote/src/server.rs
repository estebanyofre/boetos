//! Lado de la PC: acepta conexiones, vincula aparatos y atiende sus pedidos.

use std::{
    future::Future,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use iroh::{
    Endpoint, PublicKey,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::{
    Network, Route,
    pairing::{Offer, code},
    protocol::{
        self, ALPN, ChatCursor, ChatSummary, GoalSummary, MAX_SEND_IMAGE_CHARS, MAX_SEND_IMAGES,
        MAX_TEXT_BYTES, MessagePage, OLD_ALPNS, Overview, Reminder, RemoteMessage, Request,
        Response, ThemeSummary,
    },
};

/// Cuánto vale un QR.
const OFFER_TTL: Duration = Duration::from_secs(120);
/// Cuánto se espera que la persona confirme el código en la PC.
const CONFIRM_TTL: Duration = Duration::from_secs(60);
/// Cuánto puede tardar en llegar un pedido una vez abierto su flujo.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Cuánto se espera un relay antes de armar el QR.
const ONLINE_TIMEOUT: Duration = Duration::from_secs(10);
/// Conexiones de aparatos sin vincular atendidas a la vez.
const MAX_STRANGERS: usize = 4;
const MAX_NAME_CHARS: usize = 60;
/// Aparatos vinculados como máximo.
const MAX_DEVICES: usize = 10;
/// Cada cuánto se mira por dónde va una conexión abierta.
const ROUTE_EVERY: Duration = Duration::from_secs(2);

/// Un celular vinculado. `id` es su llave pública.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// Segundos desde 1970.
    pub added_at: u64,
}

/// Dónde quedan los aparatos vinculados.
pub trait DeviceStore: Send + Sync + 'static {
    /// Reemplaza la lista guardada.
    ///
    /// # Errores
    /// Si no se pudo guardar; la vinculación o el olvido no se hacen.
    fn save(&self, devices: &[Device]) -> Result<(), String>;
}

/// Lo que va pasando mientras se contesta un mensaje.
#[derive(Debug, Clone)]
pub enum Progress {
    /// El mensaje de la persona quedó guardado.
    Accepted(RemoteMessage),
    /// Un tramo más de la respuesta.
    Text(String),
}

/// Lo que la PC hace por un celular vinculado. Los errores son códigos estables.
#[async_trait]
pub trait RemoteHost: Send + Sync + 'static {
    /// Los chats (el más relevante primero) y los proyectos.
    async fn chats(&self, after: Option<ChatCursor>) -> Result<Overview, String>;

    /// El tema elegido en la PC.
    async fn theme(&self) -> Result<ThemeSummary, String>;

    /// Los recordatorios que todavía no sonaron.
    async fn reminders(&self) -> Result<Vec<Reminder>, String>;
    /// Cancela un pendiente o descarta un perdido.
    async fn remove_reminder(&self, id: u32) -> Result<(), String>;

    /// Crea un chat con ese nivel y proyecto (vacío: ninguno). `device` es la llave pública
    /// del aparato que lo pide, como en [`Device::id`].
    async fn create(
        &self,
        device: &str,
        title: String,
        approval: String,
        project: String,
    ) -> Result<ChatSummary, String>;

    /// Cambia el nivel o el proyecto de un chat; lo que venga en `None` queda igual.
    async fn configure(
        &self,
        device: &str,
        chat: &str,
        approval: Option<String>,
        project: Option<String>,
    ) -> Result<ChatSummary, String>;

    /// Una página de `chat`: últimos mensajes, anteriores a `before` o posteriores a `after`.
    /// Los límites son ordinales exclusivos y solo se admite uno. El total entra en una trama.
    async fn messages(
        &self,
        chat: &str,
        before: Option<u32>,
        after: Option<u32>,
    ) -> Result<MessagePage, String>;

    /// Guarda `text`, pide la respuesta y la devuelve ya guardada. Un reintento con el mismo
    /// `request_id` del mismo `device` devuelve el mensaje guardado sin repetir la respuesta.
    /// Se ejecuta aparte de la conexión: termina aunque el celular se desconecte.
    async fn send(
        &self,
        device: String,
        chat: String,
        text: String,
        request_id: String,
        images: Vec<String>,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String>;

    /// Aplica la decisión sobre una tarjeta del chat (solo las que se pueden decidir desde el
    /// celular), la guarda como mensaje y, si no queda otra pendiente, pide la respuesta.
    /// Devuelve el último mensaje guardado. Como [`send`](Self::send), no depende de la conexión.
    async fn resolve(
        &self,
        device: String,
        chat: String,
        card: String,
        decision: String,
        progress: mpsc::UnboundedSender<Progress>,
    ) -> Result<RemoteMessage, String>;

    /// Detiene la respuesta en curso de un chat, si la hay.
    async fn cancel(&self, chat: &str) -> Result<(), String>;

    /// Consulta o controla el objetivo de un chat ([`Request::Goal`] lista las acciones).
    async fn goal(
        &self,
        device: &str,
        chat: &str,
        action: Option<&str>,
    ) -> Result<Option<GoalSummary>, String>;

    /// Cambió la vinculación o la lista de aparatos.
    fn changed(&self);

    /// Se vinculó `device`: vuelve a poder dejar trabajo en marcha.
    fn paired(&self, device: &str);

    /// La persona olvidó `device`: hay que detener todo lo que haya puesto en marcha, también
    /// lo que siga corriendo después de contestarle. Una desconexión no llama a esto.
    fn forgotten(&self, device: &str);

    /// Un aparato vinculado quedó conectado por `route`, o cambió de ruta. `device` son los
    /// primeros 8 caracteres de su llave pública: sirve para distinguirlo sin nombrarlo.
    fn route(&self, _device: &str, _route: Route) {}
}

/// En qué está la vinculación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingStatus {
    Idle,
    /// Hay un QR esperando que lo lean.
    Offered {
        payload: String,
        seconds_left: u64,
    },
    /// Un aparato leyó el QR: falta que la persona compare el código.
    Confirm {
        name: String,
        code: String,
    },
}

enum Pairing {
    Idle,
    Offered {
        offer: Offer,
        until: Instant,
    },
    Confirm {
        peer: PublicKey,
        name: String,
        code: String,
        answer: oneshot::Sender<bool>,
    },
}

struct State {
    devices: Vec<Device>,
    pairing: Pairing,
    /// Conexiones abiertas, para cortar las de un aparato olvidado.
    open: Vec<Connection>,
}

struct Inner {
    endpoint: Endpoint,
    network: Network,
    host: Arc<dyn RemoteHost>,
    store: Arc<dyn DeviceStore>,
    state: Mutex<State>,
    strangers: Semaphore,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn known(&self, peer: &PublicKey) -> bool {
        let id = peer.to_string();
        self.state().devices.iter().any(|device| device.id == id)
    }

    fn offering(&self) -> bool {
        matches!(&self.state().pairing, Pairing::Offered { until, .. } if Instant::now() < *until)
    }
}

/// El acceso remoto de la PC, mientras está encendido.
#[derive(Clone)]
pub struct Server(Arc<Inner>);

impl Server {
    /// Abre el acceso con la llave privada `secret` y los aparatos ya vinculados.
    ///
    /// # Errores
    /// Si no se pudo abrir la red.
    pub async fn start(
        secret: &[u8; 32],
        network: Network,
        host: Arc<dyn RemoteHost>,
        store: Arc<dyn DeviceStore>,
        devices: Vec<Device>,
    ) -> Result<Self, String> {
        let alpns = std::iter::once(ALPN)
            .chain(OLD_ALPNS)
            .map(<[u8]>::to_vec)
            .collect();
        let endpoint = crate::bind(secret, network, alpns).await?;
        let server = Self(Arc::new(Inner {
            endpoint: endpoint.clone(),
            network,
            host,
            store,
            state: Mutex::new(State {
                devices,
                pairing: Pairing::Idle,
                open: Vec::new(),
            }),
            strangers: Semaphore::new(MAX_STRANGERS),
        }));
        let inner = Arc::clone(&server.0);
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let inner = Arc::clone(&inner);
                tokio::spawn(async move {
                    let Ok(accepting) = incoming.accept() else {
                        return;
                    };
                    if let Ok(connection) = accepting.await {
                        serve(inner, connection).await;
                    }
                });
            }
        });
        Ok(server)
    }

    /// Los aparatos vinculados.
    pub fn devices(&self) -> Vec<Device> {
        self.0.state().devices.clone()
    }

    /// En qué está la vinculación; un QR vencido cuenta como ninguno.
    pub fn pairing(&self) -> PairingStatus {
        match &self.0.state().pairing {
            Pairing::Offered { offer, until } => {
                let left = until.saturating_duration_since(Instant::now()).as_secs();
                if left == 0 {
                    PairingStatus::Idle
                } else {
                    PairingStatus::Offered {
                        payload: offer.payload(),
                        seconds_left: left,
                    }
                }
            }
            Pairing::Confirm { name, code, .. } => PairingStatus::Confirm {
                name: name.clone(),
                code: code.clone(),
            },
            Pairing::Idle => PairingStatus::Idle,
        }
    }

    /// Arma un QR nuevo, que reemplaza al anterior.
    ///
    /// # Errores
    /// `offline` si no hay ningún relay al alcance, `busy` si hay un aparato esperando
    /// confirmación.
    pub async fn offer(&self) -> Result<String, &'static str> {
        if self.0.network == Network::Internet {
            tokio::time::timeout(ONLINE_TIMEOUT, self.0.endpoint.online())
                .await
                .map_err(|_| "offline")?;
        }
        let offer = Offer::new(self.0.endpoint.addr());
        let payload = offer.payload();
        let mut state = self.0.state();
        if matches!(state.pairing, Pairing::Confirm { .. }) {
            return Err("busy");
        }
        state.pairing = Pairing::Offered {
            offer,
            until: Instant::now() + OFFER_TTL,
        };
        drop(state);
        self.0.host.changed();
        Ok(payload)
    }

    /// La persona contesta sobre el código que está viendo. `false` si ya no es el que espera.
    pub fn confirm(&self, code: &str, accept: bool) -> bool {
        let mut state = self.0.state();
        if !matches!(&state.pairing, Pairing::Confirm { code: waiting, .. } if waiting == code) {
            return false;
        }
        let Pairing::Confirm { answer, .. } = std::mem::replace(&mut state.pairing, Pairing::Idle)
        else {
            return false;
        };
        drop(state);
        answer.send(accept).is_ok()
    }

    /// Descarta el QR o el aparato que espera confirmación.
    pub fn cancel_pairing(&self) {
        self.0.state().pairing = Pairing::Idle;
        self.0.host.changed();
    }

    /// Quita un aparato y corta sus conexiones. Olvidar uno que no está no es un error.
    ///
    /// # Errores
    /// Si no se pudo guardar; el aparato sigue vinculado.
    pub fn forget(&self, id: &str) -> Result<(), String> {
        let mut state = self.0.state();
        let mut devices = state.devices.clone();
        devices.retain(|device| device.id != id);
        self.0.store.save(&devices)?;
        state.devices = devices;
        state.open.retain(|connection| {
            let gone = connection.remote_id().to_string() == id;
            if gone {
                connection.close(1u32.into(), b"forgotten");
            }
            !gone
        });
        drop(state);
        self.0.host.forgotten(id);
        self.0.host.changed();
        Ok(())
    }

    /// Cierra el acceso y todas las conexiones.
    pub async fn shutdown(&self) {
        self.0.state().pairing = Pairing::Idle;
        self.0.endpoint.close().await;
    }
}

/// Atiende una conexión: cada pedido llega en su propio flujo.
async fn serve(inner: Arc<Inner>, connection: Connection) {
    let peer = connection.remote_id();
    // Un desconocido solo entra mientras hay un QR a la vista, y de a pocos.
    let _stranger = if inner.known(&peer) {
        None
    } else {
        match inner.strangers.try_acquire() {
            Ok(permit) if inner.offering() => Some(permit),
            _ => {
                connection.close(2u32.into(), b"unknown");
                return;
            }
        }
    };
    if connection.alpn() != ALPN {
        reject_old_version(&connection).await;
        return;
    }
    {
        let mut state = inner.state();
        state.open.retain(|open| open.close_reason().is_none());
        state.open.push(connection.clone());
    }
    if _stranger.is_some() {
        // Sin vincular hay un solo pedido posible.
        let Ok(Ok((send, mut recv))) =
            tokio::time::timeout(REQUEST_TIMEOUT, connection.accept_bi()).await
        else {
            connection.close(2u32.into(), b"unknown");
            return;
        };
        let request = tokio::time::timeout(
            REQUEST_TIMEOUT,
            protocol::read::<Request>(&mut recv, protocol::MAX_PAIR_FRAME),
        )
        .await;
        let Ok(Ok(Request::Pair { token, name })) = request else {
            connection.close(2u32.into(), b"unknown");
            return;
        };
        if !pair(&inner, &connection, send, &token, &name).await {
            return;
        }
    }
    tokio::spawn(watch_route(Arc::clone(&inner), connection.clone()));
    while let Ok((send, recv)) = connection.accept_bi().await {
        if !inner.known(&peer) {
            connection.close(1u32.into(), b"forgotten");
            return;
        }
        tokio::spawn(answer(Arc::clone(&inner), connection.clone(), send, recv));
    }
}

/// Devuelve solo el error con la forma que entienden los APK anteriores. No interpreta su pedido.
async fn reject_old_version(connection: &Connection) {
    if let Ok(Ok((mut send, _recv))) =
        tokio::time::timeout(REQUEST_TIMEOUT, connection.accept_bi()).await
    {
        let response = Response::Error {
            code: "versión incompatible / incompatible version".into(),
        };
        if protocol::write(&mut send, &response).await.is_ok() {
            let _ = send.finish();
            let _ = tokio::time::timeout(REQUEST_TIMEOUT, send.stopped()).await;
        }
    }
    connection.close(3u32.into(), b"incompatible version");
}

/// Avisa la ruta de una conexión y cada cambio, hasta que se cierre.
async fn watch_route(inner: Arc<Inner>, connection: Connection) {
    let device: String = connection.remote_id().to_string().chars().take(8).collect();
    let mut last = None;
    loop {
        let now = crate::route_of(&connection);
        if let Some(route) = now.filter(|_| now != last) {
            inner.host.route(&device, route);
            last = now;
        }
        tokio::select! {
            _ = connection.closed() => break,
            () = tokio::time::sleep(ROUTE_EVERY) => {}
        }
    }
}

/// Resuelve un pedido de vinculación. Devuelve si el aparato quedó vinculado.
async fn pair(
    inner: &Arc<Inner>,
    connection: &Connection,
    mut send: SendStream,
    token: &str,
    name: &str,
) -> bool {
    let peer = connection.remote_id();
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let (answer, decided) = oneshot::channel();
    let valid = {
        let mut state = inner.state();
        match &state.pairing {
            Pairing::Offered { offer, until }
                if Instant::now() < *until && offer.token == token =>
            {
                let shown = code(&inner.endpoint.id(), &peer, token);
                // El QR se gasta acá, confirme o no la persona.
                state.pairing = Pairing::Confirm {
                    peer,
                    name: name.clone(),
                    code: shown,
                    answer,
                };
                true
            }
            _ => false,
        }
    };
    let accepted = valid && {
        inner.host.changed();
        tokio::select! {
            decided = tokio::time::timeout(CONFIRM_TTL, decided) => matches!(decided, Ok(Ok(true))),
            _ = connection.closed() => false,
        }
    };
    let saved = accepted && add(inner, peer, name);
    {
        let mut state = inner.state();
        if matches!(&state.pairing, Pairing::Confirm { peer: waiting, .. } if *waiting == peer) {
            state.pairing = Pairing::Idle;
        }
    }
    inner.host.changed();
    let response = if saved {
        Response::Paired
    } else {
        Response::Error {
            code: "pairing_rejected".into(),
        }
    };
    let _ = protocol::write(&mut send, &response).await;
    let _ = send.finish();
    if !saved {
        // Espera a que la respuesta llegue antes de cortar.
        let _ = tokio::time::timeout(REQUEST_TIMEOUT, send.stopped()).await;
        connection.close(2u32.into(), b"rejected");
    }
    saved
}

fn add(inner: &Arc<Inner>, peer: PublicKey, name: String) -> bool {
    let id = peer.to_string();
    let mut state = inner.state();
    let mut devices = state.devices.clone();
    devices.retain(|device| device.id != id);
    if devices.len() >= MAX_DEVICES {
        return false;
    }
    devices.push(Device {
        id,
        name,
        added_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
    });
    if inner.store.save(&devices).is_err() {
        return false;
    }
    let id = peer.to_string();
    state.devices = devices;
    drop(state);
    inner.host.paired(&id);
    true
}

/// Contesta un pedido de un aparato vinculado.
async fn answer(
    inner: Arc<Inner>,
    connection: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
) {
    let Ok(Ok(request)) = tokio::time::timeout(
        REQUEST_TIMEOUT,
        protocol::read::<Request>(&mut recv, protocol::MAX_FRAME),
    )
    .await
    else {
        return;
    };
    let device = connection.remote_id().to_string();
    let response = match request {
        Request::Pair { .. } => Err("invalid_input".to_owned()),
        Request::Chats { after } => inner.host.chats(after).await.map(Response::Chats),
        Request::Theme => inner.host.theme().await.map(Response::Theme),
        Request::Reminders => inner
            .host
            .reminders()
            .await
            .map(|items| Response::Reminders { items }),
        Request::RemoveReminder { id } => inner
            .host
            .remove_reminder(id)
            .await
            .map(|()| Response::ReminderRemoved),
        Request::Messages {
            before: Some(_),
            after: Some(_),
            ..
        } => Err("invalid_input".into()),
        Request::Messages {
            chat,
            before,
            after,
        } => inner
            .host
            .messages(&chat, before, after)
            .await
            .map(Response::Messages),
        Request::Create {
            title,
            approval,
            project,
        } => inner
            .host
            .create(&device, title, approval, project)
            .await
            .map(|chat| Response::Chat { chat }),
        Request::Configure {
            chat,
            approval,
            project,
        } => inner
            .host
            .configure(&device, &chat, approval, project)
            .await
            .map(|chat| Response::Chat { chat }),
        Request::Cancel { chat } => inner.host.cancel(&chat).await.map(|()| Response::Cancelled),
        Request::Goal { chat, action } => inner
            .host
            .goal(&device, &chat, action.as_deref())
            .await
            .map(|goal| Response::Goal { goal }),
        Request::Send {
            chat,
            text,
            request_id,
            images,
        } => {
            if (text.trim().is_empty() && images.is_empty())
                || text.len() > MAX_TEXT_BYTES
                || request_id.len() != 36
                || images.len() > MAX_SEND_IMAGES
                || images.iter().map(String::len).sum::<usize>() > MAX_SEND_IMAGE_CHARS
            {
                Err("invalid_input".to_owned())
            } else {
                let host = Arc::clone(&inner.host);
                stream(&mut send, |progress| async move {
                    host.send(device, chat, text, request_id, images, progress)
                        .await
                })
                .await
            }
        }
        Request::Resolve {
            chat,
            card,
            decision,
        } => {
            let host = Arc::clone(&inner.host);
            stream(&mut send, |progress| async move {
                host.resolve(device, chat, card, decision, progress).await
            })
            .await
        }
    };
    let response = response.unwrap_or_else(|code| Response::Error { code });
    if protocol::write(&mut send, &response).await.is_ok() {
        let _ = send.finish();
        // Sin esto, soltar la conexión puede cortar lo que todavía no salió.
        let _ = tokio::time::timeout(REQUEST_TIMEOUT, send.stopped()).await;
    }
    drop(connection);
}

/// Corre un pedido largo en una tarea propia, que sigue si el celular se desconecta, y le va
/// mandando lo que avanza.
async fn stream<F>(
    send: &mut SendStream,
    start: impl FnOnce(mpsc::UnboundedSender<Progress>) -> F,
) -> Result<Response, String>
where
    F: Future<Output = Result<RemoteMessage, String>> + Send + 'static,
{
    let (progress, mut events) = mpsc::unbounded_channel();
    let work = tokio::spawn(start(progress));
    while let Some(event) = events.recv().await {
        let response = match event {
            Progress::Accepted(message) => Response::Accepted { message },
            Progress::Text(text) => Response::Fragment { text },
        };
        if protocol::write(send, &response).await.is_err() {
            break;
        }
    }
    work.await
        .map_err(|_| "unavailable".to_owned())?
        .map(|message| Response::Done { message })
}

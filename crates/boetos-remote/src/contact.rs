//! Mensajes entre los Boetos de dos personas ([ADR-0040](../../../Docs/adr/0040-contactos-entre-personas.md)).
//!
//! Es un protocolo aparte del del teléfono (otro ALPN, otra llave, otro extremo): un contacto no
//! tiene forma de pedir lo que pide un aparato propio. Solo viajan textos que la persona vio y
//! mandó; lo que llega se guarda para leerlo y **nunca** produce un envío ni una acción.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, oneshot};

use crate::{
    Network,
    pairing::code,
    protocol::{self, MAX_PAIR_FRAME},
};

const ALPN: &[u8] = b"boetos/contact/1";
const PREFIX: &str = "boetos-contact:1:";
const MAX_INVITE: usize = 2048;
/// Cuánto vale una invitación.
const INVITE_TTL: Duration = Duration::from_secs(600);
/// Cuánto se espera que las dos personas comparen el código.
const CONFIRM_TTL: Duration = Duration::from_secs(120);
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONTACTS: usize = 20;
const MAX_NAME_CHARS: usize = 60;
/// Largo de un mensaje.
pub const MAX_CONTACT_TEXT: usize = 2000;
/// Opciones de un pedido de horario y largo de cada una.
pub const MAX_OPTIONS: usize = 6;
const MAX_OPTION_CHARS: usize = 100;
/// Mensajes por hora y por contacto, en cada sentido.
pub const PER_HOUR: usize = 20;
/// Lo que se conserva de cada contacto.
const MAX_ENTRIES: usize = 300;
/// Un envío que no llega en este tiempo se da por perdido.
const OUTBOX_TTL: u64 = 7 * 24 * 3600;

/// Una persona vinculada. `id` es su llave pública.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contact {
    pub id: String,
    pub name: String,
    addr: EndpointAddr,
    /// Segundos Unix.
    pub added_at: u64,
    /// `false` cuando alguno de los dos cortó el vínculo; se conserva lo conversado.
    pub linked: bool,
    /// Puede mandar textos. Apagado de fábrica.
    pub can_message: bool,
    /// Puede proponer horarios. Apagado de fábrica.
    pub can_schedule: bool,
}

/// En qué quedó un mensaje.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "code", rename_all = "snake_case")]
pub enum Delivery {
    /// Mío, todavía sin llegar: se reintenta.
    Pending,
    Delivered,
    Received,
    /// Mío o suyo, rechazado, con el motivo.
    Refused(String),
}

/// Lo que viaja. Con `options` es un pedido de horario; con `reply_to`, su respuesta.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Envelope {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// La opción elegida; sin ella en una respuesta, ninguna sirve.
    #[serde(default)]
    pub choice: Option<u32>,
}

/// Una línea de la conversación entre agentes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub contact: String,
    pub outgoing: bool,
    /// Segundos Unix.
    pub at: u64,
    pub delivery: Delivery,
    #[serde(flatten)]
    pub message: Envelope,
}

/// Todo lo que se guarda.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Book {
    /// El nombre con el que la persona se presenta.
    pub name: String,
    pub contacts: Vec<Contact>,
    pub entries: Vec<Entry>,
}

/// Dónde queda el [`Book`].
pub trait BookStore: Send + Sync + 'static {
    /// # Errores
    /// Si no se pudo guardar.
    fn save(&self, book: &Book) -> Result<(), String>;
    /// Cambió algo que se ve.
    fn changed(&self) {}
    /// Llegó un mensaje nuevo de `from`.
    fn arrived(&self, _from: &str) {}
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Wire {
    Hello {
        token: String,
        name: String,
        addr: EndpointAddr,
    },
    Confirm,
    Deliver(Envelope),
    Unlink,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "re", rename_all = "snake_case")]
enum Answer {
    Paired { name: String },
    Delivered,
    Refused { code: String },
}

#[derive(Debug, Serialize, Deserialize)]
struct Invite {
    addr: EndpointAddr,
    token: String,
}

/// En qué está el vínculo nuevo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Linking {
    Idle,
    /// Hay una invitación esperando.
    Invited {
        payload: String,
    },
    /// Falta que esta persona compare el código; `name` es el de la otra (vacío en quien se unió).
    Confirm {
        name: String,
        code: String,
    },
    /// Confirmado acá: falta la otra persona.
    Waiting {
        code: String,
    },
    /// No se pudo o se rechazó.
    Failed,
}

enum Phase {
    Idle,
    Invited {
        token: String,
        payload: String,
        until: Instant,
    },
    Confirm {
        name: String,
        code: String,
        answer: oneshot::Sender<bool>,
    },
    Waiting {
        code: String,
    },
    Failed,
}

struct State {
    book: Book,
    phase: Phase,
}

struct Inner {
    endpoint: Endpoint,
    network: Network,
    store: Arc<dyn BookStore>,
    state: Mutex<State>,
    strangers: Semaphore,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn clean(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl Book {
    fn contact(&self, id: &str) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }

    fn recent(&self, id: &str, outgoing: bool, at: u64) -> usize {
        self.entries
            .iter()
            .filter(|e| e.contact == id && e.outgoing == outgoing && at.saturating_sub(e.at) < 3600)
            .count()
    }

    fn push(&mut self, entry: Entry) {
        let id = entry.contact.clone();
        self.entries.push(entry);
        let total = self.entries.iter().filter(|e| e.contact == id).count();
        if total > MAX_ENTRIES
            && let Some(at) = self.entries.iter().position(|e| e.contact == id)
        {
            self.entries.remove(at);
        }
    }

    /// Decide qué hacer con lo que mandó `peer`: lo guarda como recibido o rechazado.
    fn receive(&mut self, peer: &str, message: Envelope, at: u64) -> Result<bool, &'static str> {
        let contact = self.contact(peer).filter(|c| c.linked).ok_or("unlinked")?;
        let (can_message, can_schedule) = (contact.can_message, contact.can_schedule);
        // Un reintento de algo que ya está no se repite.
        if let Some(known) = self
            .entries
            .iter()
            .find(|e| e.contact == peer && !e.outgoing && e.message.id == message.id)
        {
            return match &known.delivery {
                Delivery::Refused(_) => Err("not_allowed"),
                _ => Ok(false),
            };
        }
        if self.recent(peer, false, at) >= PER_HOUR {
            return Err("too_many");
        }
        if message.id.len() > 64
            || message.text.chars().count() > MAX_CONTACT_TEXT
            || message.options.len() > MAX_OPTIONS
            || message
                .options
                .iter()
                .any(|o| o.chars().count() > MAX_OPTION_CHARS)
        {
            return Err("invalid");
        }
        let allowed = match &message.reply_to {
            // Una respuesta solo vale para un pedido mío todavía sin contestar.
            Some(request) => {
                let asked = self
                    .entries
                    .iter()
                    .find(|e| e.contact == peer && e.outgoing && e.message.id == *request);
                let answered = self.entries.iter().any(|e| {
                    e.contact == peer && !e.outgoing && e.message.reply_to.as_ref() == Some(request)
                });
                asked.is_some_and(|asked| {
                    !asked.message.options.is_empty()
                        && !answered
                        && message.options.is_empty()
                        && message
                            .choice
                            .is_none_or(|c| (c as usize) < asked.message.options.len())
                })
            }
            None if message.options.is_empty() => can_message,
            None => can_schedule,
        };
        self.push(Entry {
            contact: peer.to_owned(),
            outgoing: false,
            at,
            delivery: if allowed {
                Delivery::Received
            } else {
                Delivery::Refused("not_allowed".into())
            },
            message,
        });
        if allowed {
            Ok(true)
        } else {
            Err("not_allowed")
        }
    }

    /// Encola un envío que la persona aprobó.
    fn queue(&mut self, to: &str, message: Envelope, at: u64) -> Result<(), &'static str> {
        self.contact(to).filter(|c| c.linked).ok_or("unlinked")?;
        if self.recent(to, true, at) >= PER_HOUR {
            return Err("too_many");
        }
        self.push(Entry {
            contact: to.to_owned(),
            outgoing: true,
            at,
            delivery: Delivery::Pending,
            message,
        });
        Ok(())
    }
}

/// Los contactos de esta PC, mientras está encendido.
#[derive(Clone)]
pub struct Contacts(Arc<Inner>);

impl Contacts {
    /// Abre el extremo con su llave propia (no la del teléfono) y lo ya guardado.
    ///
    /// # Errores
    /// Si no se pudo abrir la red.
    pub async fn start(
        secret: &[u8; 32],
        network: Network,
        store: Arc<dyn BookStore>,
        book: Book,
    ) -> Result<Self, String> {
        let endpoint = crate::bind(secret, network, vec![ALPN.to_vec()]).await?;
        let contacts = Self(Arc::new(Inner {
            endpoint: endpoint.clone(),
            network,
            store,
            state: Mutex::new(State {
                book,
                phase: Phase::Idle,
            }),
            strangers: Semaphore::new(2),
        }));
        let inner = Arc::clone(&contacts.0);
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
        Ok(contacts)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state()
    }

    /// Lo guardado.
    pub fn book(&self) -> Book {
        self.state().book.clone()
    }

    /// En qué está el vínculo nuevo.
    pub fn linking(&self) -> Linking {
        match &self.state().phase {
            Phase::Idle => Linking::Idle,
            Phase::Invited { payload, until, .. } if Instant::now() < *until => Linking::Invited {
                payload: payload.clone(),
            },
            Phase::Invited { .. } => Linking::Idle,
            Phase::Confirm { name, code, .. } => Linking::Confirm {
                name: name.clone(),
                code: code.clone(),
            },
            Phase::Waiting { code } => Linking::Waiting { code: code.clone() },
            Phase::Failed => Linking::Failed,
        }
    }

    async fn online(&self) -> Result<(), &'static str> {
        if self.0.network == Network::Internet {
            tokio::time::timeout(IO_TIMEOUT, self.0.endpoint.online())
                .await
                .map_err(|_| "offline")?;
        }
        Ok(())
    }

    fn set_name(&self, name: &str) -> Result<(), &'static str> {
        let name = clean(name, MAX_NAME_CHARS).replace('\n', " ");
        if name.is_empty() {
            return Err("invalid");
        }
        let mut state = self.state();
        state.book.name = name;
        self.0.save(&state.book)
    }

    /// Crea una invitación para pasarle a la otra persona por donde se quiera.
    ///
    /// # Errores
    /// `invalid` sin nombre, `offline` sin relay.
    pub async fn invite(&self, name: &str) -> Result<String, &'static str> {
        self.set_name(name)?;
        self.online().await?;
        let token: String = crate::new_secret()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let invite = Invite {
            addr: self.0.endpoint.addr(),
            token: token.clone(),
        };
        let json = serde_json::to_vec(&invite).map_err(|_| "invalid")?;
        let payload = format!("{PREFIX}{}", data_encoding::BASE64URL_NOPAD.encode(&json));
        self.state().phase = Phase::Invited {
            token,
            payload: payload.clone(),
            until: Instant::now() + INVITE_TTL,
        };
        self.0.store.changed();
        Ok(payload)
    }

    /// Usa la invitación de otra persona: conecta y deja el código a la vista. El vínculo se
    /// completa cuando las dos confirman.
    ///
    /// # Errores
    /// `invalid` si el texto no es una invitación, `offline` si no se llega.
    pub async fn join(&self, name: &str, payload: &str) -> Result<(), &'static str> {
        self.set_name(name)?;
        let payload = payload.trim();
        let invite: Invite = payload
            .strip_prefix(PREFIX)
            .filter(|_| payload.len() <= MAX_INVITE)
            .and_then(|text| data_encoding::BASE64URL_NOPAD.decode(text.as_bytes()).ok())
            .and_then(|json| serde_json::from_slice(&json).ok())
            .ok_or("invalid")?;
        let peer = invite.addr.id;
        if peer == self.0.endpoint.id() {
            return Err("invalid");
        }
        self.online().await?;
        let (connection, mut send, recv) = self.open(invite.addr.clone()).await?;
        let hello = Wire::Hello {
            token: invite.token.clone(),
            name: self.state().book.name.clone(),
            addr: self.0.endpoint.addr(),
        };
        protocol::write(&mut send, &hello)
            .await
            .map_err(|()| "offline")?;
        let shown = code(&peer, &self.0.endpoint.id(), &invite.token);
        let (answer, decided) = oneshot::channel();
        self.state().phase = Phase::Confirm {
            name: String::new(),
            code: shown.clone(),
            answer,
        };
        self.0.store.changed();
        let inner = Arc::clone(&self.0);
        tokio::spawn(async move {
            let linked = finish_join(&inner, send, recv, decided, invite.addr).await;
            inner.state().phase = if linked { Phase::Idle } else { Phase::Failed };
            inner.store.changed();
            drop(connection);
        });
        Ok(())
    }

    /// La persona contesta sobre el código que está viendo. `false` si ya no es ese.
    pub fn confirm(&self, code: &str, accept: bool) -> bool {
        let mut state = self.state();
        if !matches!(&state.phase, Phase::Confirm { code: shown, .. } if shown == code) {
            return false;
        }
        let next = if accept {
            Phase::Waiting {
                code: code.to_owned(),
            }
        } else {
            Phase::Idle
        };
        let Phase::Confirm { answer, .. } = std::mem::replace(&mut state.phase, next) else {
            return false;
        };
        drop(state);
        self.0.store.changed();
        answer.send(accept).is_ok()
    }

    /// Descarta la invitación o el vínculo a medias.
    pub fn cancel(&self) {
        self.state().phase = Phase::Idle;
        self.0.store.changed();
    }

    /// Cambia lo que puede hacer un contacto.
    ///
    /// # Errores
    /// `unlinked` si no existe; `storage`.
    pub fn permit(&self, id: &str, message: bool, schedule: bool) -> Result<(), &'static str> {
        let mut state = self.state();
        let contact = state
            .book
            .contacts
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("unlinked")?;
        contact.can_message = message;
        contact.can_schedule = schedule;
        self.0.save(&state.book)
    }

    /// Manda el texto (con `options`, pide un horario) que la persona vio. Queda pendiente hasta
    /// que llegue; se intenta ya y en cada [`Contacts::flush`].
    ///
    /// # Errores
    /// `invalid`, `unlinked`, `too_many`, `storage`.
    pub fn send(&self, to: &str, text: &str, options: &[String]) -> Result<(), &'static str> {
        let text = clean(text, MAX_CONTACT_TEXT + 1);
        let options: Vec<String> = options
            .iter()
            .map(|o| clean(o, MAX_OPTION_CHARS + 1))
            .filter(|o| !o.is_empty())
            .collect();
        if text.is_empty()
            || text.chars().count() > MAX_CONTACT_TEXT
            || options.len() > MAX_OPTIONS
            || options.iter().any(|o| o.chars().count() > MAX_OPTION_CHARS)
        {
            return Err("invalid");
        }
        self.queue(
            to,
            Envelope {
                id: message_id(),
                text,
                options,
                ..Envelope::default()
            },
        )
    }

    /// Contesta un pedido de horario recibido: una de sus opciones o ninguna.
    ///
    /// # Errores
    /// `invalid` si no hay un pedido así sin contestar, más los de [`Contacts::send`].
    pub fn reply(&self, to: &str, request: &str, choice: Option<u32>) -> Result<(), &'static str> {
        let text = {
            let state = self.state();
            let book = &state.book;
            let asked = book
                .entries
                .iter()
                .find(|e| e.contact == to && !e.outgoing && e.message.id == request)
                .filter(|e| e.delivery == Delivery::Received && !e.message.options.is_empty())
                .ok_or("invalid")?;
            if book.entries.iter().any(|e| {
                e.contact == to && e.outgoing && e.message.reply_to.as_deref() == Some(request)
            }) {
                return Err("invalid");
            }
            match choice {
                Some(c) => asked
                    .message
                    .options
                    .get(c as usize)
                    .ok_or("invalid")?
                    .clone(),
                None => String::new(),
            }
        };
        self.queue(
            to,
            Envelope {
                id: message_id(),
                text,
                reply_to: Some(request.to_owned()),
                choice,
                ..Envelope::default()
            },
        )
    }

    fn queue(&self, to: &str, message: Envelope) -> Result<(), &'static str> {
        {
            let mut state = self.state();
            state.book.queue(to, message, now())?;
            self.0.save(&state.book)?;
        }
        self.0.store.changed();
        let this = self.clone();
        tokio::spawn(async move { this.flush().await });
        Ok(())
    }

    /// Intenta entregar lo pendiente. Lo viejo se da por perdido.
    pub async fn flush(&self) {
        let pending: Vec<(EndpointAddr, String, Envelope, u64)> = {
            let state = self.state();
            state
                .book
                .entries
                .iter()
                .filter(|e| e.outgoing && e.delivery == Delivery::Pending)
                .filter_map(|e| {
                    let contact = state.book.contact(&e.contact)?;
                    Some((
                        contact.addr.clone(),
                        e.contact.clone(),
                        e.message.clone(),
                        e.at,
                    ))
                })
                .collect()
        };
        for (addr, contact, message, at) in pending {
            let id = message.id.clone();
            let delivery = if now().saturating_sub(at) > OUTBOX_TTL {
                Delivery::Refused("expired".into())
            } else {
                match self.deliver(addr, &Wire::Deliver(message)).await {
                    Ok(Answer::Delivered) => Delivery::Delivered,
                    Ok(Answer::Refused { code }) if code != "too_many" => Delivery::Refused(code),
                    // Apagada, sin red o con el tope: se reintenta.
                    _ => continue,
                }
            };
            let mut state = self.state();
            if delivery == Delivery::Refused("unlinked".into())
                && let Some(c) = state.book.contacts.iter_mut().find(|c| c.id == contact)
            {
                c.linked = false;
            }
            if let Some(entry) = state
                .book
                .entries
                .iter_mut()
                .find(|e| e.outgoing && e.message.id == id)
            {
                entry.delivery = delivery;
            }
            let _ = self.0.save(&state.book);
            drop(state);
            self.0.store.changed();
        }
    }

    async fn open(
        &self,
        addr: EndpointAddr,
    ) -> Result<(Connection, SendStream, RecvStream), &'static str> {
        let connection = tokio::time::timeout(IO_TIMEOUT, self.0.endpoint.connect(addr, ALPN))
            .await
            .map_err(|_| "offline")?
            .map_err(|_| "offline")?;
        let (send, recv) = connection.open_bi().await.map_err(|_| "offline")?;
        Ok((connection, send, recv))
    }

    async fn deliver(&self, addr: EndpointAddr, wire: &Wire) -> Result<Answer, &'static str> {
        let (connection, mut send, mut recv) = self.open(addr).await?;
        protocol::write(&mut send, wire)
            .await
            .map_err(|()| "offline")?;
        let _ = send.finish();
        let answer = tokio::time::timeout(
            IO_TIMEOUT,
            protocol::read::<Answer>(&mut recv, MAX_PAIR_FRAME),
        )
        .await;
        // Quien rechaza a un desconocido cierra con este código.
        let cut = matches!(
            connection.close_reason(),
            Some(iroh::endpoint::ConnectionError::ApplicationClosed(close))
                if close.error_code == iroh::endpoint::VarInt::from_u32(2)
        );
        match answer {
            Ok(Ok(answer)) => Ok(answer),
            _ if cut => Ok(Answer::Refused {
                code: "unlinked".into(),
            }),
            _ => Err("offline"),
        }
    }

    /// Corta el vínculo y avisa si puede. Con `forget`, además borra lo conversado.
    ///
    /// # Errores
    /// `storage`.
    pub async fn remove(&self, id: &str, forget: bool) -> Result<(), &'static str> {
        let addr = {
            let mut state = self.state();
            let addr = state
                .book
                .contact(id)
                .filter(|c| c.linked)
                .map(|c| c.addr.clone());
            if let Some(contact) = state.book.contacts.iter_mut().find(|c| c.id == id) {
                contact.linked = false;
            }
            for entry in &mut state.book.entries {
                if entry.contact == id && entry.delivery == Delivery::Pending {
                    entry.delivery = Delivery::Refused("unlinked".into());
                }
            }
            if forget {
                state.book.contacts.retain(|c| c.id != id);
                state.book.entries.retain(|e| e.contact != id);
            }
            self.0.save(&state.book)?;
            addr
        };
        self.0.store.changed();
        if let Some(addr) = addr {
            // Es cortesía: sin llegar, el próximo mensaje suyo se rechaza igual.
            let _ = self.deliver(addr, &Wire::Unlink).await;
        }
        Ok(())
    }

    /// Cierra el extremo.
    pub async fn shutdown(&self) {
        self.state().phase = Phase::Idle;
        self.0.endpoint.close().await;
    }
}

fn message_id() -> String {
    crate::new_secret()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, book: &Book) -> Result<(), &'static str> {
        self.store.save(book).map_err(|_| "storage")
    }

    fn link(&self, id: String, name: &str, addr: EndpointAddr) -> bool {
        let mut state = self.state();
        let name = clean(name, MAX_NAME_CHARS).replace('\n', " ");
        state.book.contacts.retain(|c| c.id != id);
        if state.book.contacts.iter().filter(|c| c.linked).count() >= MAX_CONTACTS {
            return false;
        }
        state.book.contacts.push(Contact {
            id,
            name,
            addr,
            added_at: now(),
            linked: true,
            can_message: false,
            can_schedule: false,
        });
        self.save(&state.book).is_ok()
    }
}

/// Quien se unió: manda su confirmación y espera la de la otra persona.
async fn finish_join(
    inner: &Arc<Inner>,
    mut send: SendStream,
    mut recv: RecvStream,
    decided: oneshot::Receiver<bool>,
    addr: EndpointAddr,
) -> bool {
    if !matches!(
        tokio::time::timeout(CONFIRM_TTL, decided).await,
        Ok(Ok(true))
    ) {
        return false;
    }
    if protocol::write(&mut send, &Wire::Confirm).await.is_err() {
        return false;
    }
    let _ = send.finish();
    let answer = tokio::time::timeout(
        CONFIRM_TTL,
        protocol::read::<Answer>(&mut recv, MAX_PAIR_FRAME),
    )
    .await;
    match answer {
        Ok(Ok(Answer::Paired { name })) => inner.link(addr.id.to_string(), &name, addr),
        _ => false,
    }
}

async fn reply(send: &mut SendStream, answer: &Answer) {
    if protocol::write(send, answer).await.is_ok() {
        let _ = send.finish();
        let _ = tokio::time::timeout(IO_TIMEOUT, send.stopped()).await;
    }
}

async fn serve(inner: Arc<Inner>, connection: Connection) {
    let peer = connection.remote_id();
    let id = peer.to_string();
    let linked = inner.state().book.contact(&id).is_some_and(|c| c.linked);
    // Un desconocido solo entra mientras hay una invitación, y de a uno.
    let _stranger = if linked {
        None
    } else {
        let invited =
            matches!(&inner.state().phase, Phase::Invited { until, .. } if Instant::now() < *until);
        match inner.strangers.try_acquire() {
            Ok(permit) if invited => Some(permit),
            _ => {
                connection.close(2u32.into(), b"unknown");
                return;
            }
        }
    };
    let Ok(Ok((mut send, mut recv))) =
        tokio::time::timeout(IO_TIMEOUT, connection.accept_bi()).await
    else {
        return;
    };
    let Ok(Ok(wire)) =
        tokio::time::timeout(IO_TIMEOUT, protocol::read::<Wire>(&mut recv, 32 * 1024)).await
    else {
        return;
    };
    match wire {
        Wire::Hello { token, name, addr } if !linked && addr.id == peer => {
            if accept_invite(&inner, &mut recv, &id, &token, &name, addr).await {
                let name = inner.state().book.name.clone();
                reply(&mut send, &Answer::Paired { name }).await;
            } else {
                reply(
                    &mut send,
                    &Answer::Refused {
                        code: "rejected".into(),
                    },
                )
                .await;
            }
        }
        Wire::Deliver(message) if linked => {
            let (result, from) = {
                let mut state = inner.state();
                let result = state.book.receive(&id, message, now());
                let from = state.book.contact(&id).map(|c| c.name.clone());
                let _ = inner.save(&state.book);
                (result, from.unwrap_or_default())
            };
            inner.store.changed();
            let answer = match result {
                Ok(new) => {
                    if new {
                        inner.store.arrived(&from);
                    }
                    Answer::Delivered
                }
                Err(code) => Answer::Refused { code: code.into() },
            };
            reply(&mut send, &answer).await;
        }
        Wire::Unlink if linked => {
            {
                let mut state = inner.state();
                if let Some(contact) = state.book.contacts.iter_mut().find(|c| c.id == id) {
                    contact.linked = false;
                }
                let _ = inner.save(&state.book);
            }
            inner.store.changed();
            reply(&mut send, &Answer::Delivered).await;
        }
        _ => connection.close(2u32.into(), b"unknown"),
    }
}

/// Quien invitó: hacen falta la confirmación de su persona y la de quien se une.
async fn accept_invite(
    inner: &Arc<Inner>,
    recv: &mut RecvStream,
    id: &str,
    token: &str,
    name: &str,
    addr: EndpointAddr,
) -> bool {
    let (answer, decided) = oneshot::channel();
    {
        let mut state = inner.state();
        match &state.phase {
            Phase::Invited {
                token: expected,
                until,
                ..
            } if Instant::now() < *until && expected == token => {
                // La invitación se gasta acá.
                state.phase = Phase::Confirm {
                    name: clean(name, MAX_NAME_CHARS),
                    code: code(&inner.endpoint.id(), &addr.id, token),
                    answer,
                };
            }
            _ => return false,
        }
    }
    inner.store.changed();
    let both = tokio::time::timeout(CONFIRM_TTL, async {
        let theirs = async {
            matches!(
                protocol::read::<Wire>(recv, MAX_PAIR_FRAME).await,
                Ok(Wire::Confirm)
            )
        };
        let mine = async { matches!(decided.await, Ok(true)) };
        tokio::pin!(theirs, mine);
        let (mut a, mut b) = (None, None);
        // Un no de cualquiera corta sin esperar al otro.
        while a.is_none() || b.is_none() {
            let next = tokio::select! {
                v = &mut theirs, if a.is_none() => { a = Some(v); v }
                v = &mut mine, if b.is_none() => { b = Some(v); v }
            };
            if !next {
                return false;
            }
        }
        true
    })
    .await
    .unwrap_or(false);
    let linked = both && inner.link(id.to_owned(), name, addr);
    inner.state().phase = if linked { Phase::Idle } else { Phase::Failed };
    inner.store.changed();
    linked
}

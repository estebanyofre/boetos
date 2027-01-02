//! Lado del celular.

use std::time::Duration;

use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, RecvStream, VarInt},
};
use tokio::sync::Mutex;

use crate::{
    Network, Route,
    pairing::Offer,
    protocol::{
        self, ALPN, ChatCursor, ChatSummary, GoalSummary, MAX_FRAME, MessagePage, Overview,
        Reminder, RemoteMessage, Request, Response, ThemeSummary,
    },
    server::Progress,
};

/// Máxima pausa sin bytes al leer sobre una conexión abierta.
const STALE_LIMIT: Duration = Duration::from_secs(6);
/// Tope para abrir la conexión, que por un relay puede tardar bastante más que una lectura.
const CONNECT_LIMIT: Duration = Duration::from_secs(20);

/// Fallos que la app distingue.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    /// No se llega a la PC: apagada, sin red o con el acceso apagado.
    #[error("no se pudo conectar con la computadora")]
    Unreachable,
    /// La PC contestó que no conoce este aparato: se lo olvidó o nunca se vinculó.
    #[error("la computadora no reconoce este aparato")]
    Unlinked,
    /// La PC rechazó el pedido, con su código.
    #[error("la computadora respondió: {0}")]
    Refused(String),
}

/// Si la PC cerró la conexión por no conocer este aparato (los códigos de `server.rs`).
fn unlinked(connection: &Connection) -> bool {
    matches!(
        connection.close_reason(),
        Some(ConnectionError::ApplicationClosed(close))
            if close.error_code == VarInt::from_u32(1) || close.error_code == VarInt::from_u32(2)
    )
}

/// Por qué falló un pedido que no llegó a tener respuesta.
fn lost(connection: &Connection) -> ClientError {
    if unlinked(connection) {
        ClientError::Unlinked
    } else {
        ClientError::Unreachable
    }
}

/// Conexión de un celular con su PC. Reconecta sola en el pedido siguiente a un corte.
pub struct Client {
    endpoint: Endpoint,
    computer: Offer,
    connection: Mutex<Option<Connection>>,
}

impl Client {
    /// Prepara el cliente con la llave privada del celular y lo leído del QR. No conecta.
    ///
    /// # Errores
    /// [`ClientError::Unreachable`] si no se pudo abrir la red.
    pub async fn new(
        secret: &[u8; 32],
        network: Network,
        computer: Offer,
    ) -> Result<Self, ClientError> {
        let endpoint = crate::bind(secret, network, Vec::new())
            .await
            .map_err(|_| ClientError::Unreachable)?;
        Ok(Self {
            endpoint,
            computer,
            connection: Mutex::new(None),
        })
    }

    async fn connection(&self) -> Result<Connection, ClientError> {
        let mut slot = self.connection.lock().await;
        if let Some(connection) = slot.as_ref().filter(|c| c.close_reason().is_none()) {
            return Ok(connection.clone());
        }
        let connection = self
            .endpoint
            .connect(self.computer.addr.clone(), ALPN)
            .await
            .map_err(|_| ClientError::Unreachable)?;
        *slot = Some(connection.clone());
        Ok(connection)
    }

    async fn request(&self, request: &Request) -> Result<(Connection, RecvStream), ClientError> {
        let connection = self.connection().await?;
        let recv = Self::on_connection(&connection, request).await?;
        Ok((connection, recv))
    }

    /// Abre un flujo en `connection`, envía el pedido y devuelve su lector.
    async fn on_connection(
        connection: &Connection,
        request: &Request,
    ) -> Result<RecvStream, ClientError> {
        let (mut send, recv) = connection.open_bi().await.map_err(|_| lost(connection))?;
        // Si la PC ya cerró, escribir falla: se averigua el motivo al leer.
        let _ = protocol::write(&mut send, request).await;
        let _ = send.finish();
        Ok(recv)
    }

    async fn response(
        connection: &Connection,
        recv: &mut RecvStream,
    ) -> Result<Response, ClientError> {
        match protocol::read(recv, MAX_FRAME).await {
            Ok(Response::Error { code }) => Err(ClientError::Refused(code)),
            Ok(response) => Ok(response),
            Err(()) => Err(lost(connection)),
        }
    }

    async fn ask_once(&self, request: &Request) -> Result<Response, ClientError> {
        let (connection, mut recv) = self.request(request).await?;
        Self::response(&connection, &mut recv).await
    }

    /// Un pedido que se puede repetir: mide inactividad y reintenta una vez tras un corte,
    /// sin cerrar los flujos de respuesta de otros pedidos.
    async fn ask(&self, request: Request) -> Result<Response, ClientError> {
        let connection = self.connect_read().await?;
        match Self::read_request(&connection, &request).await {
            Err(ClientError::Unreachable) => {
                let mut slot = self.connection.lock().await;
                if slot
                    .as_ref()
                    .is_some_and(|active| active.stable_id() == connection.stable_id())
                {
                    slot.take();
                }
                drop(slot);
                self.endpoint.network_change().await;
                Self::read_request(&self.connect_read().await?, &request).await
            }
            result => result,
        }
    }

    /// La conexión abierta o una nueva, con [`CONNECT_LIMIT`] para establecerla.
    async fn connect_read(&self) -> Result<Connection, ClientError> {
        tokio::time::timeout(CONNECT_LIMIT, self.connection())
            .await
            .map_err(|_| ClientError::Unreachable)?
    }

    /// Envía una lectura con plazo inicial y recibe la trama mientras siga llegando.
    async fn read_request(
        connection: &Connection,
        request: &Request,
    ) -> Result<Response, ClientError> {
        let mut recv = tokio::time::timeout(STALE_LIMIT, Self::on_connection(connection, request))
            .await
            .map_err(|_| ClientError::Unreachable)??;
        match protocol::read_with_idle(&mut recv, STALE_LIMIT).await {
            Ok(Response::Error { code }) => Err(ClientError::Refused(code)),
            Ok(response) => Ok(response),
            Err(()) => Err(lost(connection)),
        }
    }

    /// Por dónde va hoy la conexión; `None` si no hay ninguna abierta.
    pub async fn route(&self) -> Option<Route> {
        let slot = self.connection.lock().await;
        slot.as_ref()
            .filter(|c| c.close_reason().is_none())
            .and_then(crate::route_of)
    }

    async fn connected(&self) -> bool {
        let slot = self.connection.lock().await;
        slot.as_ref().is_some_and(|c| c.close_reason().is_none())
    }

    /// Pide la vinculación y espera a que la persona confirme el código en la PC.
    ///
    /// # Errores
    /// [`ClientError::Refused`] si el QR venció, ya se usó o la persona la rechazó.
    pub async fn pair(&self, name: &str) -> Result<(), ClientError> {
        let request = Request::Pair {
            token: self.computer.token.clone(),
            name: name.to_owned(),
        };
        match self.ask_once(&request).await {
            Ok(Response::Paired) => Ok(()),
            // Sin un QR vigente la PC corta como a cualquier desconocido.
            Err(ClientError::Unlinked) => Err(ClientError::Refused("pairing_rejected".into())),
            Err(error) => Err(error),
            Ok(_) => Err(ClientError::Unreachable),
        }
    }

    /// Una página de chats, desde el inicio o después del cursor que devolvió la PC.
    pub async fn chats(&self, after: Option<ChatCursor>) -> Result<Overview, ClientError> {
        match self.ask(Request::Chats { after }).await? {
            Response::Chats(overview) => Ok(overview),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// El tema elegido en la PC. Una PC anterior a ADR-0021 no contesta: queda como
    /// [`ClientError::Unreachable`] y el teléfono sigue con el que tenía.
    pub async fn theme(&self) -> Result<ThemeSummary, ClientError> {
        match self.ask(Request::Theme).await? {
            Response::Theme(theme) => Ok(theme),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Los recordatorios pendientes de la PC.
    pub async fn reminders(&self) -> Result<Vec<Reminder>, ClientError> {
        match self.ask(Request::Reminders).await? {
            Response::Reminders { items } => Ok(items),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Un pedido que no se puede repetir: antes se comprueba la conexión, que se rehace si
    /// hace falta.
    async fn checked(&self, request: &Request) -> Result<(Connection, RecvStream), ClientError> {
        if self.connected().await {
            self.chats(None).await?;
        }
        self.request(request).await
    }

    /// Crea un chat con ese nivel y proyecto (vacío: ninguno).
    pub async fn create(
        &self,
        title: &str,
        approval: &str,
        project: &str,
    ) -> Result<ChatSummary, ClientError> {
        let request = Request::Create {
            title: title.to_owned(),
            approval: approval.to_owned(),
            project: project.to_owned(),
        };
        let (connection, mut recv) = self.checked(&request).await?;
        match Self::response(&connection, &mut recv).await? {
            Response::Chat { chat } => Ok(chat),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Cambia el nivel o el proyecto de un chat; `None` deja como está.
    pub async fn configure(
        &self,
        chat: &str,
        approval: Option<&str>,
        project: Option<&str>,
    ) -> Result<ChatSummary, ClientError> {
        let request = Request::Configure {
            chat: chat.to_owned(),
            approval: approval.map(str::to_owned),
            project: project.map(str::to_owned),
        };
        match self.ask(request).await? {
            Response::Chat { chat } => Ok(chat),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Últimos mensajes de `chat`, o página antes/después del ordinal exclusivo. Los dos
    /// límites a la vez no son válidos. Devuelve también si la PC está respondiendo.
    pub async fn messages(
        &self,
        chat: &str,
        before: Option<u32>,
        after: Option<u32>,
    ) -> Result<MessagePage, ClientError> {
        let request = Request::Messages {
            chat: chat.to_owned(),
            before,
            after,
        };
        match self.ask(request).await? {
            Response::Messages(page) => Ok(page),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Envía un mensaje con el UUID `request_id`, avisa por `progress` y devuelve la respuesta.
    /// Si se corta, la PC la termina igual. Reutilizar el id confirma el mensaje ya guardado
    /// sin enviarlo de nuevo; en ese caso devuelve ese mensaje y se puede recargar el historial.
    pub async fn send(
        &self,
        chat: &str,
        text: &str,
        request_id: &str,
        images: Vec<String>,
        progress: impl FnMut(Progress),
    ) -> Result<RemoteMessage, ClientError> {
        let request = Request::Send {
            chat: chat.to_owned(),
            text: text.to_owned(),
            request_id: request_id.to_owned(),
            images,
        };
        self.follow(request, progress).await
    }

    /// Decide una tarjeta (`once` o `reject`) y sigue como [`send`](Self::send).
    pub async fn resolve(
        &self,
        chat: &str,
        card: &str,
        decision: &str,
        progress: impl FnMut(Progress),
    ) -> Result<RemoteMessage, ClientError> {
        let request = Request::Resolve {
            chat: chat.to_owned(),
            card: card.to_owned(),
            decision: decision.to_owned(),
        };
        self.follow(request, progress).await
    }

    async fn follow(
        &self,
        request: Request,
        mut progress: impl FnMut(Progress),
    ) -> Result<RemoteMessage, ClientError> {
        let (connection, mut recv) = self.checked(&request).await?;
        loop {
            match Self::response(&connection, &mut recv).await? {
                Response::Accepted { message } => progress(Progress::Accepted(message)),
                Response::Fragment { text } => progress(Progress::Text(text)),
                Response::Done { message } => return Ok(message),
                _ => return Err(ClientError::Unreachable),
            }
        }
    }

    /// Detiene la respuesta en curso de un chat.
    pub async fn cancel(&self, chat: &str) -> Result<(), ClientError> {
        let request = Request::Cancel {
            chat: chat.to_owned(),
        };
        match self.ask(request).await? {
            Response::Cancelled => Ok(()),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// El objetivo del chat, tras aplicar `action` (`start`, `pause` o `cancel`) si viene.
    /// `Refused("not_found")` si se pide una acción sin objetivo.
    pub async fn goal(
        &self,
        chat: &str,
        action: Option<&str>,
    ) -> Result<Option<GoalSummary>, ClientError> {
        let request = Request::Goal {
            chat: chat.to_owned(),
            action: action.map(str::to_owned),
        };
        match self.ask(request).await? {
            Response::Goal { goal } => Ok(goal),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Cancela un recordatorio pendiente o descarta uno perdido. `Refused("not_found")` si ya
    /// no está.
    pub async fn remove_reminder(&self, id: u32) -> Result<(), ClientError> {
        match self.ask(Request::RemoveReminder { id }).await? {
            Response::ReminderRemoved => Ok(()),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Cierra la red del cliente.
    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}

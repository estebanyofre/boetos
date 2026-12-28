//! Lado del celular.

use std::time::Duration;

use iroh::{
    Endpoint,
    endpoint::{Connection, RecvStream},
};
use tokio::sync::Mutex;

use crate::{
    Network,
    pairing::Offer,
    protocol::{self, ALPN, ChatSummary, MAX_FRAME, RemoteMessage, Request, Response},
    server::Progress,
};

/// Cuánto se le da a una conexión ya abierta antes de darla por muerta. Una que se cortó sin
/// aviso (la PC se reinició, el teléfono cambió de red) no se entera sola hasta mucho después.
const STALE_LIMIT: Duration = Duration::from_secs(6);

/// Fallos que la app distingue.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    /// No se llega a la PC: apagada, sin red, acceso apagado o este aparato no está vinculado.
    #[error("no se pudo conectar con la computadora")]
    Unreachable,
    /// La PC rechazó el pedido, con su código.
    #[error("la computadora respondió: {0}")]
    Refused(String),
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

    async fn request(&self, request: &Request) -> Result<RecvStream, ClientError> {
        let connection = self.connection().await?;
        let (mut send, recv) = connection
            .open_bi()
            .await
            .map_err(|_| ClientError::Unreachable)?;
        protocol::write(&mut send, request)
            .await
            .map_err(|()| ClientError::Unreachable)?;
        send.finish().map_err(|_| ClientError::Unreachable)?;
        Ok(recv)
    }

    async fn response(recv: &mut RecvStream) -> Result<Response, ClientError> {
        match protocol::read(recv, MAX_FRAME).await {
            Ok(Response::Error { code }) => Err(ClientError::Refused(code)),
            Ok(response) => Ok(response),
            Err(()) => Err(ClientError::Unreachable),
        }
    }

    async fn ask_once(&self, request: &Request) -> Result<Response, ClientError> {
        let mut recv = self.request(request).await?;
        Self::response(&mut recv).await
    }

    /// Un pedido que se puede repetir: si falla sobre una conexión reutilizada, la suelta,
    /// conecta de nuevo y lo repite una vez. No usar para vincular ni para enviar.
    async fn ask(&self, request: Request) -> Result<Response, ClientError> {
        if !self.connected().await {
            return self.ask_once(&request).await;
        }
        match tokio::time::timeout(STALE_LIMIT, self.ask_once(&request)).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(refused @ ClientError::Refused(_))) => Err(refused),
            Ok(Err(ClientError::Unreachable)) | Err(_) => {
                // Se suelta sin cerrar: una respuesta en curso sobre ella sigue si está viva.
                self.connection.lock().await.take();
                self.endpoint.network_change().await;
                self.ask_once(&request).await
            }
        }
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
        match self.ask_once(&request).await? {
            Response::Paired => Ok(()),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// La lista de chats.
    pub async fn chats(&self) -> Result<Vec<ChatSummary>, ClientError> {
        match self.ask(Request::Chats).await? {
            Response::Chats { chats } => Ok(chats),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Los últimos mensajes de un chat y si hay anteriores.
    pub async fn messages(&self, chat: &str) -> Result<(Vec<RemoteMessage>, bool), ClientError> {
        let request = Request::Messages {
            chat: chat.to_owned(),
        };
        match self.ask(request).await? {
            Response::Messages { messages, earlier } => Ok((messages, earlier)),
            _ => Err(ClientError::Unreachable),
        }
    }

    /// Envía un mensaje (en un chat nuevo si `chat` es `None`), avisa por `progress` y devuelve
    /// la respuesta. Si se corta, la PC la termina igual: hay que volver a pedir los mensajes.
    pub async fn send(
        &self,
        chat: Option<&str>,
        text: &str,
        mut progress: impl FnMut(Progress),
    ) -> Result<RemoteMessage, ClientError> {
        let request = Request::Send {
            chat: chat.map(str::to_owned),
            text: text.to_owned(),
        };
        // Un envío no se repite: antes se comprueba la conexión, que se rehace si hace falta.
        if self.connected().await {
            self.chats().await?;
        }
        let mut recv = self.request(&request).await?;
        loop {
            match Self::response(&mut recv).await? {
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

    /// Cierra la red del cliente.
    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}

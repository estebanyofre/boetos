//! Lo que viaja entre el celular y la PC: un flujo por pedido, con tramas de longitud (u32
//! big-endian) y JSON. El celular manda un [`Request`] y recibe una o más [`Response`].

use std::collections::BTreeMap;

use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Un cambio incompatible del protocolo cambia el número.
pub(crate) const ALPN: &[u8] = b"boetos/remote/5";
/// Se negocian únicamente para informar la incompatibilidad al APK anterior.
pub(crate) const OLD_ALPNS: [&[u8]; 3] =
    [b"boetos/remote/2", b"boetos/remote/3", b"boetos/remote/4"];
/// Tope de una trama en cualquier sentido.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// Tope del pedido de un aparato todavía sin vincular.
pub(crate) const MAX_PAIR_FRAME: usize = 4 * 1024;
/// Tope del texto que el celular puede escribir, igual que el del panel.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Imágenes por envío del celular (ADR-0028).
pub const MAX_SEND_IMAGES: usize = 4;
/// Tope del base64 de todas las de un envío: con el texto, entra en una trama.
pub const MAX_SEND_IMAGE_CHARS: usize = 3 * 1024 * 1024;

/// Lo único que un celular puede pedir. Claves, ajustes y servidores MCP no tienen pedido a
/// propósito. `approval` es `manual`, `semi_automatic` o `automatic`; un proyecto vacío es
/// ninguno.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum Request {
    Pair {
        token: String,
        name: String,
    },
    Chats {
        after: Option<ChatCursor>,
    },
    /// El tema elegido en la PC, para verse igual.
    Theme,
    /// Los recordatorios pendientes y perdidos, para listarlos y programar las alarmas.
    Reminders,
    /// Cancelar uno pendiente o descartar uno perdido (ADR-0025).
    RemoveReminder {
        id: u32,
    },
    Messages {
        chat: String,
        before: Option<u32>,
        after: Option<u32>,
    },
    Create {
        title: String,
        approval: String,
        project: String,
    },
    Configure {
        chat: String,
        approval: Option<String>,
        project: Option<String>,
    },
    Send {
        chat: String,
        text: String,
        /// UUID de este envío; el teléfono conserva el mismo al reintentar.
        request_id: String,
        /// PNG o JPEG en base64.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
    },
    /// Decidir una tarjeta; `decision` es `once` o `reject`.
    Resolve {
        chat: String,
        card: String,
        decision: String,
    },
    Cancel {
        chat: String,
    },
    /// El objetivo de un chat; `action` es `start` (retomar), `pause` o `cancel`, o ninguna
    /// para solo consultarlo (ADR-0032). Desde el teléfono no se crea ni se edita.
    Goal {
        chat: String,
        #[serde(default)]
        action: Option<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub(crate) enum Response {
    Paired,
    Chats(Overview),
    Theme(ThemeSummary),
    Reminders {
        items: Vec<Reminder>,
    },
    Chat {
        chat: ChatSummary,
    },
    Messages(MessagePage),
    /// El mensaje del celular quedó guardado; la respuesta sigue aunque se corte la conexión.
    Accepted {
        message: RemoteMessage,
    },
    Fragment {
        text: String,
    },
    Done {
        message: RemoteMessage,
    },
    Cancelled,
    ReminderRemoved,
    Goal {
        goal: Option<GoalSummary>,
    },
    /// `code` es un código estable para que la app lo traduzca.
    Error {
        code: String,
    },
}

/// El objetivo de un chat como lo ve el teléfono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalSummary {
    pub text: String,
    /// `active`, `paused`, `met`, `stopped` o `cancelled`.
    pub state: String,
    pub turns: u32,
    pub max_turns: u32,
    /// Lo que falta o por qué se detuvo.
    pub note: String,
}

/// Un chat en la lista.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    /// Nivel de aprobación: `manual`, `semi_automatic` o `automatic`.
    pub approval: String,
    /// Id de su proyecto; vacío sin proyecto.
    pub project: String,
}

/// Límite exclusivo de una página de chats, en el orden de actividad de la PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCursor {
    pub activity: i64,
    pub created_at: String,
    pub id: String,
}

/// Un proyecto registrado en la PC. La carpeta no viaja.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
}

/// Lo que muestra la pantalla de inicio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    pub chats: Vec<ChatSummary>,
    pub projects: Vec<ProjectSummary>,
    /// Nivel con el que nacen los chats.
    pub default_approval: String,
    /// Siguiente página, o `None` si esta es la última.
    pub next: Option<ChatCursor>,
    /// Ids de chats que están respondiendo, incluso fuera de esta página.
    pub responding: Vec<String>,
}

/// Mensajes de una página, del más antiguo al más nuevo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePage {
    pub messages: Vec<RemoteMessage>,
    /// Quedan mensajes en la dirección solicitada.
    pub more: bool,
    pub responding: bool,
}

/// El tema elegido en la PC (ADR-0021): solo datos, ya validados por ella.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeSummary {
    pub id: String,
    /// Colores por nombre (`base`, `accent`…); los opcionales pueden faltar.
    pub palette: BTreeMap<String, String>,
    /// Saludo por idioma (`es`, `en`); puede estar vacío.
    pub greeting: BTreeMap<String, String>,
    /// El dibujo del personaje; `None` para el robot integrado.
    pub svg: Option<String>,
}

/// Un recordatorio pendiente o perdido (ADR-0022, ADR-0025).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: u32,
    pub text: String,
    /// Cuándo suena, en segundos Unix.
    pub at: u64,
    /// Su hora pasó sin que la PC pudiera avisar. Una PC anterior no lo manda.
    #[serde(default)]
    pub lost: bool,
}

/// Estado terminal de una respuesta. El texto detenido o fallido no se reproduce por voz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMessageStatus {
    Complete,
    Stopped,
    Failed,
}

/// Un mensaje de un chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMessage {
    pub id: String,
    pub chat: String,
    /// `user`, `assistant` o `system`.
    pub role: String,
    pub content: String,
    /// Posición dentro del chat, desde 1.
    pub ordinal: u32,
    pub status: RemoteMessageStatus,
    pub error_code: Option<String>,
}

/// Escribe una trama.
pub(crate) async fn write<T: Serialize>(stream: &mut SendStream, value: &T) -> Result<(), ()> {
    let body = serde_json::to_vec(value).map_err(|_| ())?;
    if body.len() > MAX_FRAME {
        return Err(());
    }
    let length = u32::try_from(body.len()).map_err(|_| ())?;
    stream
        .write_all(&length.to_be_bytes())
        .await
        .map_err(|_| ())?;
    stream.write_all(&body).await.map_err(|_| ())
}

/// Lee una trama de hasta `limit` bytes; falla sin reservar memoria si anuncia más.
pub(crate) async fn read<T: DeserializeOwned>(
    stream: &mut RecvStream,
    limit: usize,
) -> Result<T, ()> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await.map_err(|_| ())?;
    let length = u32::from_be_bytes(length) as usize;
    if length > limit {
        return Err(());
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.map_err(|_| ())?;
    serde_json::from_slice(&body).map_err(|_| ())
}

/// Lee una trama con un límite por pausa, no por tamaño de la transferencia.
/// Un encabezado o cuerpo incompleto, sin bytes nuevos por `idle`, da error.
pub(crate) async fn read_with_idle<T: DeserializeOwned>(
    stream: &mut RecvStream,
    idle: std::time::Duration,
) -> Result<T, ()> {
    let mut length = [0; 4];
    fill_with_idle(stream, &mut length, idle).await?;
    let length = u32::from_be_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(());
    }
    let mut body = vec![0; length];
    fill_with_idle(stream, &mut body, idle).await?;
    serde_json::from_slice(&body).map_err(|_| ())
}

/// Llena el tramo pendiente; cada lectura con bytes renueva `idle`.
async fn fill_with_idle(
    stream: &mut RecvStream,
    mut remaining: &mut [u8],
    idle: std::time::Duration,
) -> Result<(), ()> {
    while !remaining.is_empty() {
        let size = tokio::time::timeout(idle, stream.read(remaining))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?
            .filter(|size| *size != 0)
            .ok_or(())?;
        remaining = &mut remaining[size..];
    }
    Ok(())
}

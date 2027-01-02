//! Acceso al agente desde un celular vinculado ([ADR-0018](../../../Docs/adr/0018-acceso-desde-el-celular.md)).
//!
//! La PC corre un [`Server`] y el celular un [`Client`]; los dos hablan por iroh, que cifra de
//! punta a punta y autentica a cada extremo con su llave. El crate no sabe de Tauri ni de
//! SQLite: lo que el celular puede pedir lo resuelve un [`RemoteHost`] y los aparatos se
//! guardan por un [`DeviceStore`].

mod client;
mod contact;
mod pairing;
mod protocol;
mod server;

use iroh::endpoint::presets;

pub use client::{Client, ClientError};
pub use contact::{
    Book, BookStore, Contact, Contacts, Delivery, Entry, Envelope, Linking, MAX_CONTACT_TEXT,
    MAX_OPTIONS, PER_HOUR,
};
pub use pairing::{Offer, OfferError, pairing_code};
pub use protocol::{
    ChatCursor, ChatSummary, GoalSummary, MAX_FRAME, MAX_SEND_IMAGE_CHARS, MAX_SEND_IMAGES,
    MAX_TEXT_BYTES, MessagePage, Overview, ProjectSummary, Reminder, RemoteMessage,
    RemoteMessageStatus, ThemeSummary,
};
pub use server::{Device, DeviceStore, PairingStatus, Progress, RemoteHost, Server};

/// Por dónde viajan hoy los datos de una conexión. Suele empezar por relay y pasar a directa
/// cuando las dos redes lo permiten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Direct,
    Relay,
}

/// La ruta elegida de una conexión; `None` mientras no hay ninguna elegida.
pub(crate) fn route_of(connection: &iroh::endpoint::Connection) -> Option<Route> {
    let paths = connection.paths();
    let selected = paths.iter().find(|path| path.is_selected())?;
    Some(if selected.is_relay() {
        Route::Relay
    } else {
        Route::Direct
    })
}

/// Por dónde se conectan los aparatos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Relays y directorio públicos de n0: atraviesa NAT.
    Internet,
    /// Solo loopback, sin relay ni directorio. Para pruebas.
    Loopback,
}

/// Llave privada nueva de un aparato. Es un secreto: quien la tenga se hace pasar por él.
pub fn new_secret() -> [u8; 32] {
    iroh::SecretKey::generate().to_bytes()
}

async fn bind(
    secret: &[u8; 32],
    network: Network,
    alpns: Vec<Vec<u8>>,
) -> Result<iroh::Endpoint, String> {
    let secret = iroh::SecretKey::from_bytes(secret);
    let builder = match network {
        Network::Internet => iroh::Endpoint::builder(presets::N0),
        Network::Loopback => iroh::Endpoint::builder(presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .map_err(|error| error.to_string())?,
    };
    builder
        .secret_key(secret)
        .alpns(alpns)
        .bind()
        .await
        .map_err(|error| error.to_string())
}

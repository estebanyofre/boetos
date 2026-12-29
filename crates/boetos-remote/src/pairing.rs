//! Vinculación: lo que lleva el QR y el código que la persona compara en los dos aparatos.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use iroh::{EndpointAddr, PublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const PREFIX: &str = "boetos-pair:1:";
const MAX_PAYLOAD: usize = 2048;

/// El QR no es una vinculación de Boetos o está dañado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("el código no es una vinculación de Boetos")]
pub struct OfferError;

/// Lo que dice el QR: dónde está la PC (con su llave pública) y un permiso de un solo uso para
/// pedir la vinculación.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    pub(crate) addr: EndpointAddr,
    pub(crate) token: String,
}

impl Offer {
    pub(crate) fn new(addr: EndpointAddr) -> Self {
        // 32 bytes del generador seguro del sistema, sin sumar otra dependencia.
        let token = HEXLOWER.encode(&crate::new_secret());
        Self { addr, token }
    }

    /// El texto que va en el QR.
    pub fn payload(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        format!("{PREFIX}{}", BASE64URL_NOPAD.encode(&json))
    }

    /// Lee el texto de un QR.
    ///
    /// # Errores
    /// [`OfferError`] si no empieza como una vinculación, es demasiado largo o no se entiende.
    pub fn parse(payload: &str) -> Result<Self, OfferError> {
        let encoded = payload
            .strip_prefix(PREFIX)
            .filter(|_| payload.len() <= MAX_PAYLOAD)
            .ok_or(OfferError)?;
        let json = BASE64URL_NOPAD
            .decode(encoded.as_bytes())
            .map_err(|_| OfferError)?;
        serde_json::from_slice(&json).map_err(|_| OfferError)
    }
}

/// Código de 6 dígitos que las dos pantallas muestran. Depende de las dos llaves: quien
/// fotografíe el QR y se adelante produce otro código que el del celular de la persona.
pub(crate) fn code(computer: &PublicKey, phone: &PublicKey, token: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(computer.as_bytes());
    hash.update(phone.as_bytes());
    hash.update(token.as_bytes());
    let digest = hash.finalize();
    let number = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    format!("{:06}", number % 1_000_000)
}

/// El código que el celular con esta llave privada tiene que mostrar al usar `offer`.
pub fn pairing_code(offer: &Offer, phone_secret: &[u8; 32]) -> String {
    let phone = iroh::SecretKey::from_bytes(phone_secret).public();
    code(&offer.addr.id, &phone, &offer.token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> PublicKey {
        iroh::SecretKey::generate().public()
    }

    #[test]
    fn the_qr_text_round_trips_and_rejects_anything_else() {
        let offer = Offer::new(EndpointAddr::new(key()));
        let read = Offer::parse(&offer.payload()).unwrap();
        assert_eq!(read.addr, offer.addr);
        assert_eq!(read.token, offer.token);
        assert_eq!(offer.token.len(), 64);
        for bad in ["", "https://example.test", PREFIX, "boetos-pair:1:%%%"] {
            assert_eq!(Offer::parse(bad).unwrap_err(), OfferError, "{bad}");
        }
        assert!(Offer::parse(&format!("{PREFIX}{}", "a".repeat(MAX_PAYLOAD))).is_err());
    }

    #[test]
    fn the_code_has_six_digits_and_depends_on_both_keys() {
        let (computer, phone, other) = (key(), key(), key());
        let shown = code(&computer, &phone, "t");
        assert_eq!(shown.len(), 6);
        assert!(shown.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(shown, code(&computer, &phone, "t"));
        // Dos valores de 6 dígitos al azar coinciden una vez en un millón.
        assert_ne!(shown, code(&computer, &other, "t"));
    }
}

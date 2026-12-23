//! Host-only API credential storage. References are identifiers, never secrets.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex},
};

use keyring_core::{CredentialStore as KeyringStore, Entry, Error as KeyringError};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

const SERVICE: &str = "app.boetos.desktop";
const MAX_REFERENCE_LENGTH: usize = 128;

// Serialize operations even when callers construct separate handles to the same OS store.
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// Errors safe to log or map to IPC errors. They never retain native error details.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialError {
    #[error("invalid credential reference")]
    InvalidReference,
    #[error("invalid credential secret")]
    InvalidSecret,
    #[error("credential secret exceeds the native store's size limit")]
    SecretTooLong,
    #[error("native credential storage is unavailable")]
    Unavailable,
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[error("native credential storage is unsupported on this platform")]
    UnsupportedPlatform,
}

impl From<KeyringError> for CredentialError {
    fn from(error: KeyringError) -> Self {
        match error {
            KeyringError::TooLong(_, _) => Self::SecretTooLong,
            KeyringError::BadEncoding(mut data) | KeyringError::BadDataFormat(mut data, _) => {
                data.zeroize();
                Self::InvalidSecret
            }
            _ => Self::Unavailable,
        }
    }
}

/// A credential read by the host. The owned text is wiped when dropped.
pub(crate) struct CredentialSecret(Zeroizing<String>);

impl CredentialSecret {
    /// Borrow the secret only for the provider's authentication.
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for CredentialSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CredentialSecret([redacted])")
    }
}

/// Separa el destino de la clave dentro de la misma entrada. Una clave no admite espacios, así
/// que una entrada sin este separador es de una versión anterior y todavía no tiene destino.
const BOUND: char = ' ';
/// Destino de una clave que no se puede enviar a ninguno hasta que la persona la reescriba.
pub(crate) const NOWHERE: &str = "-";

/// Una clave leída para un destino concreto.
#[derive(Debug)]
pub(crate) enum KeyFor {
    Missing,
    /// Hay clave, pero es de otro destino (o no tiene): no se entrega.
    Elsewhere,
    Ready(CredentialSecret),
}

/// Destino de una URL base: esquema, host y puerto, que es lo que decide quién recibe la clave.
/// `None` si no es una dirección http(s) con host.
pub(crate) fn destination(url: &str) -> Option<String> {
    let url = tauri::Url::parse(url.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host())
        .then(|| url.origin().ascii_serialization())
}

pub(crate) struct CredentialStore {
    store: Arc<KeyringStore>,
    modifiers: Option<HashMap<&'static str, &'static str>>,
}

impl CredentialStore {
    /// Select the OS store. Credentials are only accessed when an operation is requested.
    #[cfg(target_os = "windows")]
    pub(crate) fn native() -> Result<Self, CredentialError> {
        Ok(Self {
            store: windows_native_keyring_store::Store::new()?,
            // Persist for this user on this machine, without enterprise roaming.
            modifiers: Some(HashMap::from([("persistence", "Local")])),
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn native() -> Result<Self, CredentialError> {
        Ok(Self {
            store: apple_native_keyring_store::keychain::Store::new()?,
            modifiers: None,
        })
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    pub(crate) fn native() -> Result<Self, CredentialError> {
        Err(CredentialError::UnsupportedPlatform)
    }

    /// An isolated in-memory store for host tests. Each instance starts empty.
    #[cfg(test)]
    pub(crate) fn mock() -> Self {
        Self {
            store: keyring_core::mock::Store::new().expect("create in-memory credential store"),
            modifiers: None,
        }
    }

    /// Store or replace an API credential under a stable, host-selected reference.
    pub(crate) fn set(&self, reference: &str, secret: &str) -> Result<(), CredentialError> {
        if !valid_secret(secret) {
            return Err(CredentialError::InvalidSecret);
        }
        self.write(reference, secret)
    }

    /// Guarda la clave junto con el único destino ([`destination`] o [`NOWHERE`]) al que se
    /// puede enviar. Van en la misma entrada: se reemplazan juntos y cambiar los ajustes no
    /// alcanza para mandarla a otro lado.
    ///
    /// # Errores
    /// `InvalidSecret` si la clave o el destino están vacíos o llevan espacios.
    pub(crate) fn set_for(
        &self,
        reference: &str,
        destination: &str,
        secret: &str,
    ) -> Result<(), CredentialError> {
        if !valid_secret(secret) || !valid_secret(destination) {
            return Err(CredentialError::InvalidSecret);
        }
        let entry = Zeroizing::new(format!("{destination}{BOUND}{secret}"));
        self.write(reference, &entry)
    }

    /// La clave, solo si `destination` es el suyo. Una sin destino cuenta como de otro lado:
    /// hay que atarla antes con [`Self::bind`].
    pub(crate) fn get_for(
        &self,
        reference: &str,
        destination: &str,
    ) -> Result<KeyFor, CredentialError> {
        Ok(match self.read(reference)? {
            None => KeyFor::Missing,
            Some((Some(bound), secret)) if bound == destination => KeyFor::Ready(secret),
            Some(_) => KeyFor::Elsewhere,
        })
    }

    /// Ata a `destination` una clave guardada por una versión anterior; no toca las que ya
    /// tienen destino ni las que no existen.
    pub(crate) fn bind(&self, reference: &str, destination: &str) -> Result<(), CredentialError> {
        match self.read(reference)? {
            Some((None, secret)) => self.set_for(reference, destination, secret.expose()),
            _ => Ok(()),
        }
    }

    /// Destino de la clave guardada: `None` si no hay clave, `Some(None)` si no tiene destino.
    pub(crate) fn bound_to(
        &self,
        reference: &str,
    ) -> Result<Option<Option<String>>, CredentialError> {
        Ok(self
            .read(reference)?
            .map(|(bound, _)| bound.filter(|bound| bound != NOWHERE)))
    }

    /// Read a credential; `None` means the store confirmed the item does not exist.
    pub(crate) fn get(&self, reference: &str) -> Result<Option<CredentialSecret>, CredentialError> {
        Ok(self.read(reference)?.map(|(_, secret)| secret))
    }

    fn write(&self, reference: &str, entry: &str) -> Result<(), CredentialError> {
        let _guard = STORE_LOCK
            .lock()
            .map_err(|_| CredentialError::Unavailable)?;
        self.entry(reference)?.set_secret(entry.as_bytes())?;
        Ok(())
    }

    /// Lee la entrada y separa el destino, si tiene, de la clave.
    fn read(
        &self,
        reference: &str,
    ) -> Result<Option<(Option<String>, CredentialSecret)>, CredentialError> {
        let _guard = STORE_LOCK
            .lock()
            .map_err(|_| CredentialError::Unavailable)?;
        let bytes = match self.entry(reference)?.get_secret() {
            Ok(bytes) => bytes,
            Err(KeyringError::NoEntry) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let text = String::from_utf8(bytes).map_err(|error| {
            error.into_bytes().zeroize();
            CredentialError::InvalidSecret
        })?;
        let text = Zeroizing::new(text);
        let (bound, secret) = match text.split_once(BOUND) {
            Some((bound, secret)) => (Some(bound.to_owned()), secret),
            None => (None, text.as_str()),
        };
        if !valid_secret(secret) {
            return Err(CredentialError::InvalidSecret);
        }
        let secret = CredentialSecret(Zeroizing::new(secret.to_owned()));
        Ok(Some((bound, secret)))
    }

    /// Delete a credential. Deleting an already absent credential succeeds.
    pub(crate) fn delete(&self, reference: &str) -> Result<(), CredentialError> {
        let _guard = STORE_LOCK
            .lock()
            .map_err(|_| CredentialError::Unavailable)?;
        match self.entry(reference)?.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn entry(&self, reference: &str) -> Result<Entry, CredentialError> {
        // Windows matches targets case-insensitively; require canonical IDs on both platforms.
        if reference.is_empty()
            || reference.len() > MAX_REFERENCE_LENGTH
            || !reference.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
        {
            return Err(CredentialError::InvalidReference);
        }
        // Build directly so neither production nor tests can change the backend globally.
        Ok(self
            .store
            .build(SERVICE, reference, self.modifiers.as_ref())?)
    }
}

fn valid_secret(secret: &str) -> bool {
    !secret.is_empty()
        && !secret
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_rotates_and_deletes_with_an_isolated_mock() {
        let store = CredentialStore::mock();
        let other = CredentialStore::mock();
        let reference = "provider-1";
        assert!(store.get(reference).unwrap().is_none());
        store.set(reference, "fake-first").unwrap();
        assert!(other.get(reference).unwrap().is_none());
        assert_eq!(
            store.get(reference).unwrap().unwrap().expose(),
            "fake-first"
        );
        store.set(reference, "fake-rotated").unwrap();
        let secret = store.get(reference).unwrap().unwrap();
        assert_eq!(secret.expose(), "fake-rotated");
        assert_eq!(format!("{secret:?}"), "CredentialSecret([redacted])");
        store.delete(reference).unwrap();
        store.delete(reference).unwrap();
        assert!(store.get(reference).unwrap().is_none());
    }

    #[test]
    fn rejects_invalid_references_and_leaves_the_previous_secret_intact() {
        let store = CredentialStore::mock();
        for reference in ["", "PROVIDER", "a/b", "a\0b", "á"] {
            assert_eq!(
                store.get(reference).unwrap_err(),
                CredentialError::InvalidReference,
            );
        }
        store.set("provider", "fake-first").unwrap();
        assert_eq!(
            store.set("provider", "fake\ninvalid").unwrap_err(),
            CredentialError::InvalidSecret,
        );
        assert_eq!(
            store.get("provider").unwrap().unwrap().expose(),
            "fake-first"
        );
    }

    #[test]
    fn a_bound_key_is_only_given_to_its_destination() {
        let store = CredentialStore::mock();
        let (home, other) = ("https://api.example.test", "https://otro.example.test");
        assert!(matches!(store.get_for("k", home), Ok(KeyFor::Missing)));
        store.set_for("k", home, "fake-key").unwrap();
        assert!(
            matches!(store.get_for("k", home), Ok(KeyFor::Ready(s)) if s.expose() == "fake-key")
        );
        assert!(matches!(store.get_for("k", other), Ok(KeyFor::Elsewhere)));
        // Atar otra vez no la muda.
        store.bind("k", other).unwrap();
        assert_eq!(store.bound_to("k").unwrap(), Some(Some(home.to_owned())));
        assert_eq!(store.get("k").unwrap().unwrap().expose(), "fake-key");
        // Reemplazarla con un valor inválido conserva la anterior con su destino.
        assert!(store.set_for("k", other, "con espacio").is_err());
        assert!(matches!(store.get_for("k", home), Ok(KeyFor::Ready(_))));
    }

    #[test]
    fn a_key_from_an_older_version_is_withheld_until_it_is_bound() {
        let store = CredentialStore::mock();
        let home = "https://api.example.test";
        store.set("k", "fake-old").unwrap();
        assert!(matches!(store.get_for("k", home), Ok(KeyFor::Elsewhere)));
        store.bind("k", home).unwrap();
        assert!(
            matches!(store.get_for("k", home), Ok(KeyFor::Ready(s)) if s.expose() == "fake-old")
        );
        store.set("n", "fake-old").unwrap();
        store.bind("n", NOWHERE).unwrap();
        assert_eq!(store.bound_to("n").unwrap(), Some(None));
        assert!(matches!(store.get_for("n", home), Ok(KeyFor::Elsewhere)));
    }

    #[test]
    fn the_destination_is_scheme_host_and_port() {
        for (url, expected) in [
            (
                "https://API.example.test/v1",
                Some("https://api.example.test"),
            ),
            (
                "https://api.example.test:443/v2",
                Some("https://api.example.test"),
            ),
            ("http://127.0.0.1:1234/v1", Some("http://127.0.0.1:1234")),
            (
                "https://api.example.test@malo.test/v1",
                Some("https://malo.test"),
            ),
            ("ftp://api.example.test", None),
            ("no es una url", None),
            ("", None),
        ] {
            assert_eq!(destination(url).as_deref(), expected, "{url}");
        }
    }

    #[test]
    fn inaccessible_storage_is_not_reported_as_missing() {
        let store = CredentialStore::mock();
        let entry = store.entry("provider").unwrap();
        let credential = entry
            .as_any()
            .downcast_ref::<keyring_core::mock::Cred>()
            .unwrap();
        credential.set_error(KeyringError::NoStorageAccess(Box::new(
            std::io::Error::other("mock backend detail"),
        )));
        let error = store.get("provider").unwrap_err();
        assert_eq!(error, CredentialError::Unavailable);
        assert_eq!(
            error.to_string(),
            "native credential storage is unavailable"
        );
    }
}

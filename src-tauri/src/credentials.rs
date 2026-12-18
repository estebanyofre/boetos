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
        let _guard = STORE_LOCK
            .lock()
            .map_err(|_| CredentialError::Unavailable)?;
        self.entry(reference)?.set_secret(secret.as_bytes())?;
        Ok(())
    }

    /// Read a credential; `None` means the store confirmed the item does not exist.
    pub(crate) fn get(&self, reference: &str) -> Result<Option<CredentialSecret>, CredentialError> {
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
        let secret = CredentialSecret(Zeroizing::new(text));
        if !valid_secret(secret.expose()) {
            return Err(CredentialError::InvalidSecret);
        }
        Ok(Some(secret))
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

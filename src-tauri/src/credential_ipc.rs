use std::sync::Arc;

use tauri::State;
use zeroize::Zeroizing;

use crate::{
    contract::{CredentialIpcError, CredentialStatus},
    credentials::{CredentialError, CredentialStore},
};

/// Native store handle. Creating it does not touch the OS vault.
pub struct DesktopCredentials(Arc<CredentialStore>);

impl DesktopCredentials {
    pub fn native() -> Result<Self, CredentialError> {
        Ok(Self(Arc::new(CredentialStore::native()?)))
    }

    /// Handle compartido para que el host lea la clave al crear el cliente del proveedor.
    pub(crate) fn store(&self) -> Arc<CredentialStore> {
        Arc::clone(&self.0)
    }
}

impl From<CredentialError> for CredentialIpcError {
    fn from(error: CredentialError) -> Self {
        match error {
            CredentialError::InvalidReference => Self::InvalidReference,
            CredentialError::InvalidSecret => Self::InvalidSecret,
            CredentialError::SecretTooLong => Self::SecretTooLong,
            _ => Self::Unavailable,
        }
    }
}

/// OS vault calls can block; keep them off the async runtime threads.
async fn blocking<T: Send + 'static>(
    store: &DesktopCredentials,
    job: impl FnOnce(&CredentialStore) -> Result<T, CredentialError> + Send + 'static,
) -> Result<T, CredentialIpcError> {
    let store = Arc::clone(&store.0);
    tauri::async_runtime::spawn_blocking(move || job(&store))
        .await
        .map_err(|_| CredentialIpcError::Unavailable)?
        .map_err(Into::into)
}

impl DesktopCredentials {
    async fn status(&self, reference: String) -> Result<CredentialStatus, CredentialIpcError> {
        blocking(self, move |store| {
            Ok(CredentialStatus {
                saved: store.get(&reference)?.is_some(),
            })
        })
        .await
    }

    async fn save(&self, reference: String, secret: String) -> Result<(), CredentialIpcError> {
        // Wipe our copy of the IPC argument once the store has taken it.
        let secret = Zeroizing::new(secret);
        blocking(self, move |store| store.set(&reference, &secret)).await
    }

    async fn delete(&self, reference: String) -> Result<(), CredentialIpcError> {
        blocking(self, move |store| store.delete(&reference)).await
    }
}

#[tauri::command]
pub async fn credential_status(
    credentials: State<'_, DesktopCredentials>,
    reference: String,
) -> Result<CredentialStatus, CredentialIpcError> {
    credentials.status(reference).await
}

#[tauri::command]
pub async fn save_credential(
    credentials: State<'_, DesktopCredentials>,
    reference: String,
    secret: String,
) -> Result<(), CredentialIpcError> {
    credentials.save(reference, secret).await
}

#[tauri::command]
pub async fn delete_credential(
    credentials: State<'_, DesktopCredentials>,
    reference: String,
) -> Result<(), CredentialIpcError> {
    credentials.delete(reference).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Solo el almacén en memoria: nunca se toca el del SO.
    fn mock() -> DesktopCredentials {
        DesktopCredentials(Arc::new(CredentialStore::mock()))
    }

    #[tokio::test]
    async fn status_save_and_delete_never_return_the_secret() {
        let credentials = mock();
        let reference = || "provider-1".to_owned();
        assert_eq!(
            credentials.status(reference()).await.unwrap(),
            CredentialStatus { saved: false }
        );
        credentials
            .save(reference(), "fake-first".into())
            .await
            .unwrap();
        assert_eq!(
            credentials.status(reference()).await.unwrap(),
            CredentialStatus { saved: true }
        );
        credentials
            .save(reference(), "fake-rotated".into())
            .await
            .unwrap();
        assert_eq!(
            credentials.0.get("provider-1").unwrap().unwrap().expose(),
            "fake-rotated"
        );
        credentials.delete(reference()).await.unwrap();
        credentials.delete(reference()).await.unwrap();
        assert!(!credentials.status(reference()).await.unwrap().saved);
    }

    #[tokio::test]
    async fn invalid_input_maps_to_stable_errors_and_keeps_the_previous_secret() {
        let credentials = mock();
        assert_eq!(
            credentials.status("PROVIDER".into()).await.unwrap_err(),
            CredentialIpcError::InvalidReference
        );
        assert_eq!(
            credentials
                .save("a/b".into(), "fake".into())
                .await
                .unwrap_err(),
            CredentialIpcError::InvalidReference
        );
        credentials
            .save("provider".into(), "fake-first".into())
            .await
            .unwrap();
        assert_eq!(
            credentials
                .save("provider".into(), "con espacio".into())
                .await
                .unwrap_err(),
            CredentialIpcError::InvalidSecret
        );
        assert_eq!(
            credentials.0.get("provider").unwrap().unwrap().expose(),
            "fake-first"
        );
    }
}

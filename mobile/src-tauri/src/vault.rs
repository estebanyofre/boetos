//! Puente con `VaultPlugin.kt`: huella o PIN y un secreto cifrado con Android Keystore. Fuera
//! de Android no hay almacén y todo falla.

use tauri::{AppHandle, Runtime, plugin::TauriPlugin};

type Reply<T> = Result<T, String>;

#[cfg(target_os = "android")]
mod android {
    use serde::Deserialize;
    use serde_json::{Value, json};
    use tauri::{
        AppHandle, Manager, Runtime,
        plugin::{PluginHandle, mobile::PluginInvokeError},
    };

    use super::Reply;

    pub(super) struct Vault<R: Runtime>(pub PluginHandle<R>);

    #[derive(Deserialize)]
    pub(super) struct Opened {
        pub value: Option<String>,
    }

    pub(super) async fn call<R: Runtime, T: serde::de::DeserializeOwned>(
        app: &AppHandle<R>,
        command: &str,
        args: Value,
    ) -> Reply<T> {
        app.state::<Vault<R>>()
            .0
            .run_mobile_plugin_async(command, args)
            .await
            .map_err(|error| match error {
                PluginInvokeError::InvokeRejected(response) => {
                    response.code.unwrap_or_else(|| "storage".into())
                }
                _ => "storage".into(),
            })
    }

    pub(super) fn none() -> Value {
        json!({})
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    let builder = tauri::plugin::Builder::new("vault");
    #[cfg(target_os = "android")]
    let builder = builder.setup(|app, api| {
        use tauri::Manager;
        let handle = api.register_android_plugin("app.boetos.mobile", "VaultPlugin")?;
        app.manage(android::Vault(handle));
        Ok(())
    });
    builder.build()
}

/// Pide huella o PIN. Habilita el almacén por unos minutos.
pub async fn authenticate(app: &AppHandle, title: String) -> Reply<()> {
    #[cfg(target_os = "android")]
    return android::call::<_, serde_json::Value>(
        app,
        "authenticate",
        serde_json::json!({ "title": title }),
    )
    .await
    .map(drop);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, title);
        Err("storage".into())
    }
}

/// El secreto guardado, o `None` si no hay.
pub async fn open(app: &AppHandle) -> Reply<Option<String>> {
    #[cfg(target_os = "android")]
    return android::call::<_, android::Opened>(app, "open", android::none())
        .await
        .map(|opened| opened.value);
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("storage".into())
    }
}

/// Guarda el secreto cifrado.
pub async fn seal(app: &AppHandle, value: String) -> Reply<()> {
    #[cfg(target_os = "android")]
    return android::call::<_, serde_json::Value>(
        app,
        "seal",
        serde_json::json!({ "value": value }),
    )
    .await
    .map(drop);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, value);
        Err("storage".into())
    }
}

/// Borra el secreto y su clave.
pub async fn clear(app: &AppHandle) -> Reply<()> {
    #[cfg(target_os = "android")]
    return android::call::<_, serde_json::Value>(app, "clear", android::none())
        .await
        .map(drop);
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("storage".into())
    }
}

//! Puente con `PlacePlugin.kt`: lugares y recordatorios por lugar (ADR-0037). Nada de esto pasa
//! por `boetos-remote`: la PC no lo recibe.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Runtime, plugin::TauriPlugin};

type Reply<T> = Result<T, String>;

#[derive(Serialize, Deserialize)]
pub struct Position {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct Stored {
    state: String,
}

#[cfg(target_os = "android")]
struct Places<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    let builder = tauri::plugin::Builder::new("places");
    #[cfg(target_os = "android")]
    let builder = builder.setup(|app, api| {
        use tauri::Manager;
        let handle = api.register_android_plugin("app.boetos.mobile", "PlacePlugin")?;
        app.manage(Places(handle));
        Ok(())
    });
    builder.build()
}

async fn call<T: serde::de::DeserializeOwned>(
    app: &AppHandle,
    command: &str,
    args: impl Serialize,
) -> Reply<T> {
    #[cfg(target_os = "android")]
    {
        use tauri::{Manager, plugin::mobile::PluginInvokeError};
        app.state::<Places<tauri::Wry>>()
            .0
            .run_mobile_plugin_async(command, args)
            .await
            .map_err(|error| match error {
                PluginInvokeError::InvokeRejected(response) => {
                    response.code.unwrap_or_else(|| "places".into())
                }
                _ => "places".into(),
            })
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, command, args);
        Err("places".into())
    }
}

/// Lo guardado, con lo que Android ya haya avisado.
#[tauri::command]
pub async fn places_read(app: AppHandle) -> Reply<Value> {
    let stored = call::<Stored>(&app, "read", json!({})).await?;
    serde_json::from_str(&stored.state).map_err(|_| "places".into())
}

/// La posición actual, pidiendo el permiso si falta.
///
/// # Errores
/// `location` sin permiso, con la ubicación apagada o sin señal.
#[tauri::command]
pub async fn places_locate(app: AppHandle) -> Reply<Position> {
    call(&app, "locate", json!({})).await
}

/// Reemplaza lugares y recordatorios y deja las geocercas iguales.
///
/// # Errores
/// `location` o `background` si falta el permiso para avisar.
#[tauri::command]
pub async fn places_sync(app: AppHandle, state: Value) -> Reply<()> {
    call::<Value>(&app, "sync", json!({ "state": state.to_string() }))
        .await
        .map(drop)
}

/// Borra lugares, recordatorios y geocercas (al olvidar la PC).
#[tauri::command]
pub async fn places_clear(app: AppHandle) -> Reply<()> {
    call::<Value>(&app, "clear", json!({})).await.map(drop)
}

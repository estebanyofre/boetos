//! Puente con `VoicePlugin.kt`: dictado y lectura en voz alta con los motores del teléfono.

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Runtime, ipc::Channel, plugin::TauriPlugin};

type Reply<T> = Result<T, String>;

/// Lo que se va entendiendo mientras la persona habla.
#[derive(Clone, Serialize, Deserialize)]
pub struct Partial {
    text: String,
}

#[derive(Deserialize)]
struct Heard {
    text: String,
}

#[derive(Deserialize)]
struct Spoken {
    completed: bool,
}

#[cfg(target_os = "android")]
struct Voice<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    let builder = tauri::plugin::Builder::new("voice");
    #[cfg(target_os = "android")]
    let builder = builder.setup(|app, api| {
        use tauri::Manager;
        let handle = api.register_android_plugin("app.boetos.mobile", "VoicePlugin")?;
        app.manage(Voice(handle));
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
        app.state::<Voice<tauri::Wry>>()
            .0
            .run_mobile_plugin_async(command, args)
            .await
            .map_err(|error| match error {
                PluginInvokeError::InvokeRejected(response) => {
                    response.code.unwrap_or_else(|| "speech".into())
                }
                _ => "speech".into(),
            })
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, command, args);
        Err("speech".into())
    }
}

/// Escucha hasta que la persona hace una pausa y devuelve lo dicho; vacío si no se oyó nada.
///
/// # Errores
/// `microphone` sin permiso, `no_recognizer` si el teléfono no tiene reconocedor o `speech`.
#[tauri::command]
pub async fn listen(app: AppHandle, language: String, partial: Channel<Partial>) -> Reply<String> {
    #[derive(Serialize)]
    struct Args {
        language: String,
        partial: Channel<Partial>,
    }
    call::<Heard>(&app, "listen", Args { language, partial })
        .await
        .map(|heard| heard.text)
}

/// Termina la escucha con lo oído hasta ahora.
#[tauri::command]
pub async fn stop_listening(app: AppHandle) -> Reply<()> {
    call::<serde_json::Value>(&app, "stopListening", json!({}))
        .await
        .map(drop)
}

/// Lee un texto y devuelve al terminar si llegó al final.
///
/// # Errores
/// `no_voice` si el teléfono no tiene motor de voz o `speech`.
#[tauri::command]
pub async fn speak(app: AppHandle, language: String, text: String) -> Reply<bool> {
    call::<Spoken>(&app, "speak", json!({ "language": language, "text": text }))
        .await
        .map(|spoken| spoken.completed)
}

#[tauri::command]
pub async fn stop_speaking(app: AppHandle) -> Reply<()> {
    call::<serde_json::Value>(&app, "stopSpeaking", json!({}))
        .await
        .map(drop)
}

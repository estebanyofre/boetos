//! Inicio de Boetos junto con la sesión del sistema operativo (solo panel).

use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_autostart::ManagerExt;

use crate::contract::PANEL_LABEL;

type Reply<T> = Result<T, &'static str>;

/// Rechaza a cualquier ventana que no sea el panel.
fn panel(window: &WebviewWindow) -> Reply<()> {
    if window.label() == PANEL_LABEL {
        Ok(())
    } else {
        Err("forbidden")
    }
}

/// Dice si Boetos está registrado para iniciar con el sistema.
///
/// Falla con `autostart_failed` si el sistema no deja consultar el registro.
#[tauri::command]
pub async fn get_autostart(window: WebviewWindow, app: AppHandle) -> Reply<bool> {
    panel(&window)?;
    app.autolaunch().is_enabled().map_err(|e| {
        log_warn!("autoarranque: no se pudo consultar: {e}");
        "autostart_failed"
    })
}

/// Activa o desactiva el inicio con el sistema y devuelve el estado resultante.
///
/// Es idempotente: pedir el estado actual no cambia nada. Falla con
/// `autostart_failed` si el sistema rechaza el cambio; el llamador debe volver
/// a mostrar el estado real.
#[tauri::command]
pub async fn set_autostart(window: WebviewWindow, app: AppHandle, enabled: bool) -> Reply<bool> {
    panel(&window)?;
    let launcher = app.autolaunch();
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    if let Err(error) = result {
        log_warn!("autoarranque: no se pudo cambiar: {error}");
        return Err("autostart_failed");
    }
    launcher.is_enabled().map_err(|_| "autostart_failed")
}

//! Selector de carpetas y archivos del sistema operativo (solo panel).
//!
//! Abre el explorador nativo (no uno propio) para que la persona elija una ruta en lugar de
//! escribirla. La ventana del panel es la propietaria del diálogo, de modo que queda por
//! encima y bloquea solo a esa ventana.

use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::contract::{PANEL_LABEL, WORKFLOWS_LABEL};

type Reply<T> = Result<T, &'static str>;

/// Largo máximo del título y de cada extensión que acepta el comando.
const MAX_TEXT: usize = 120;

/// Pide al sistema que la persona elija una carpeta (`mode` = `"folder"`) o un archivo
/// (`"file"`). `title` es el título de la ventana; `extensions` (solo para archivos) limita lo
/// visible, sin el punto: `["exe"]`, `["bin", "gguf"]`.
///
/// Devuelve la ruta elegida o `None` si la persona canceló. Errores estables: `denied` (no es el
/// panel), `invalid` (modo o parámetros no válidos) y `unavailable` (el sistema no pudo abrir el
/// explorador o devolvió una ruta que no es un archivo local).
#[tauri::command]
pub async fn pick_path(
    app: AppHandle,
    window: WebviewWindow,
    mode: String,
    title: String,
    extensions: Vec<String>,
) -> Reply<Option<String>> {
    if ![PANEL_LABEL, WORKFLOWS_LABEL].contains(&window.label()) {
        return Err("denied");
    }
    let valid_extension =
        |e: &String| !e.is_empty() && e.len() <= 16 && e.chars().all(|c| c.is_ascii_alphanumeric());
    if !matches!(mode.as_str(), "folder" | "file")
        || title.chars().count() > MAX_TEXT
        || extensions.len() > 12
        || !extensions.iter().all(valid_extension)
    {
        return Err("invalid");
    }
    // `blocking_*` no puede correr en el hilo principal: se hace en un hilo aparte.
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_parent(&window);
        if !title.trim().is_empty() {
            dialog = dialog.set_title(title.trim());
        }
        if mode == "folder" {
            dialog.blocking_pick_folder()
        } else {
            if !extensions.is_empty() {
                let list: Vec<&str> = extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter("Archivos", &list);
            }
            dialog.blocking_pick_file()
        }
    })
    .await
    .map_err(|_| "unavailable")?;
    match picked {
        None => Ok(None),
        Some(path) => path
            .into_path()
            .map(|p| Some(p.to_string_lossy().into_owned()))
            .map_err(|_| "unavailable"),
    }
}

#[cfg(test)]
mod tests {
    /// Las extensiones se validan en el comando; este test fija la regla para no aflojarla.
    #[test]
    fn extensions_must_be_short_and_alphanumeric() {
        let ok = |e: &str| {
            !e.is_empty() && e.len() <= 16 && e.chars().all(|c| c.is_ascii_alphanumeric())
        };
        assert!(ok("exe") && ok("gguf"));
        assert!(!ok("") && !ok("*.exe") && !ok("a/b") && !ok(&"x".repeat(17)));
    }
}

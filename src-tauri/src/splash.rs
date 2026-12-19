//! Pantalla de bienvenida: aparece al arrancar y se cierra 5 segundos después
//! de que cargaron todas las ventanas de la app.
//!
//! Es una ventana sin permisos de IPC (no tiene capability): solo muestra una
//! página estática. El host le avisa por `eval` cuando todo cargó, para que
//! cambie el texto y llene la barra durante la espera.

use std::{collections::HashSet, sync::Mutex, time::Duration};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::contract::{AVATAR_LABEL, PANEL_LABEL};

/// Etiqueta de la ventana.
pub const SPLASH_LABEL: &str = "splash";
/// Cuánto sigue visible después de que la app terminó de cargar.
const LINGER: Duration = Duration::from_secs(5);
/// Si alguna página nunca avisa, se cierra igual pasado este tiempo.
const GIVE_UP: Duration = Duration::from_secs(60);

/// Ventanas cuya carga falta para dar la app por lista.
struct Pending(Mutex<HashSet<&'static str>>);

/// Muestra la pantalla de bienvenida. `panel` indica si el panel se crea al
/// arrancar (con `BOETOS_LAZY_PANEL` no, y no se lo espera).
///
/// Un fallo al crearla no debe impedir que la app arranque: el llamador lo registra.
pub fn show(app: &AppHandle, panel: bool) -> tauri::Result<()> {
    let mut expected = HashSet::from([AVATAR_LABEL]);
    if panel {
        expected.insert(PANEL_LABEL);
    }
    app.manage(Pending(Mutex::new(expected)));
    let splash =
        WebviewWindowBuilder::new(app, SPLASH_LABEL, WebviewUrl::App("splash.html".into()))
            .title("Boetos")
            .inner_size(448.0, 328.0)
            .center()
            .decorations(false)
            .shadow(false)
            .transparent(true)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .on_navigation(|_| true)
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .build()?;
    log_info!("splash: visible");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(GIVE_UP).await;
        close(&app, &splash, "tiempo máximo");
    });
    Ok(())
}

/// Anota que `label` terminó de cargar; cuando faltan cero, empieza la cuenta
/// regresiva de cierre.
pub fn page_loaded(app: &AppHandle, label: &str) {
    let Some(pending) = app.try_state::<Pending>() else {
        return;
    };
    let done = match pending.0.lock() {
        Ok(mut set) => set.remove(label) && set.is_empty(),
        Err(_) => false,
    };
    if !done {
        return;
    }
    let Some(splash) = app.get_webview_window(SPLASH_LABEL) else {
        return;
    };
    log_info!("splash: app cargada, se cierra en {} s", LINGER.as_secs());
    if let Err(error) = splash.eval("document.body.classList.add('ready')") {
        log_warn!("splash: no se pudo marcar como lista: {error}");
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LINGER).await;
        close(&app, &splash, "app cargada");
    });
}

fn close(app: &AppHandle, splash: &WebviewWindow, reason: &str) {
    if app.get_webview_window(SPLASH_LABEL).is_none() {
        return;
    }
    match splash.destroy() {
        Ok(()) => log_info!("splash: cerrada ({reason})"),
        Err(error) => log_warn!("splash: no se pudo cerrar: {error}"),
    }
}

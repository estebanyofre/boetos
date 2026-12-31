//! Ventana de workflows (TK #57): lista, lienzo y trazas, aparte del panel
//! porque un lienzo de nodos no cabe en él.
//!
//! La crea el shell (`windows: []`), una sola instancia. Cerrarla la oculta, de
//! modo que reabrirla es inmediato y conserva su estado; el tamaño y la posición
//! se guardan en el directorio de datos para recordarlos entre sesiones.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

use crate::{
    contract::{PANEL_LABEL, WORKFLOWS_LABEL},
    data_dir,
    shell::{allow_desktop_navigation, report, trace_page_load, with_audio_policy},
};

/// El workflow que la ventana debe abrir (`{id}`), para una ventana ya cargada.
pub const WORKFLOWS_OPEN_EVENT: &str = "workflows_open";
const WORKFLOWS_VISIBILITY_EVENT: &str = "workflows_visibility";

const MIN_WIDTH: u32 = 720;
const MIN_HEIGHT: u32 = 480;

/// Geometría guardada, en píxeles físicos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Placement {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn state_file(app: &AppHandle) -> Option<PathBuf> {
    data_dir::resolve(app)
        .ok()
        .map(|dir| dir.join("workflows-window.json"))
}

/// Lee la geometría guardada; un archivo roto o un tamaño por debajo del mínimo se ignoran.
fn load_placement(app: &AppHandle) -> Option<Placement> {
    let text = std::fs::read_to_string(state_file(app)?).ok()?;
    let saved: Placement = serde_json::from_str(&text).ok()?;
    sane(saved)
}

/// Descarta geometrías inservibles (ventana minimizada en Windows guarda -32000).
fn sane(saved: Placement) -> Option<Placement> {
    (saved.width >= MIN_WIDTH
        && saved.height >= MIN_HEIGHT
        && saved.x > -10_000
        && saved.y > -10_000)
        .then_some(saved)
}

fn save_placement(window: &WebviewWindow) {
    let (Ok(position), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let Some(placement) = sane(Placement {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    }) else {
        return;
    };
    if let (Some(file), Ok(text)) = (
        state_file(window.app_handle()),
        serde_json::to_string(&placement),
    ) {
        let _ = std::fs::write(file, text);
    }
}

/// `true` si la esquina superior izquierda cae dentro de algún monitor conectado.
fn on_some_monitor(window: &WebviewWindow, placement: &Placement) -> bool {
    window.available_monitors().is_ok_and(|monitors| {
        monitors.iter().any(|monitor| {
            let origin = monitor.position();
            let size = monitor.size();
            placement.x >= origin.x
                && placement.y >= origin.y
                && placement.x < origin.x + size.width as i32 - 80
                && placement.y < origin.y + size.height as i32 - 80
        })
    })
}

fn build(app: &AppHandle, target: Option<&str>) -> tauri::Result<WebviewWindow> {
    let url = match target {
        Some(id) => format!("workflows.html#{id}"),
        None => "workflows.html".to_owned(),
    };
    let window = with_audio_policy(WebviewWindowBuilder::new(
        app,
        WORKFLOWS_LABEL,
        WebviewUrl::App(url.into()),
    ))
    .on_navigation(allow_desktop_navigation)
    .on_page_load(trace_page_load)
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .title("Boetos · Workflows")
    // Sin decoración nativa: la página dibuja su propia titlebar (TK #61),
    // con arrastre y botones de ventana, para seguir al tema.
    .decorations(false)
    .inner_size(1120.0, 720.0)
    .min_inner_size(f64::from(MIN_WIDTH), f64::from(MIN_HEIGHT))
    .center()
    .visible(false)
    .build()?;
    if let Some(saved) = load_placement(app)
        && on_some_monitor(&window, &saved)
    {
        report(window.set_size(PhysicalSize::new(saved.width, saved.height)));
        report(window.set_position(PhysicalPosition::new(saved.x, saved.y)));
    }
    let closing = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            save_placement(&closing);
            report(closing.hide().and_then(|()| {
                closing.emit_to(WORKFLOWS_LABEL, WORKFLOWS_VISIBILITY_EVENT, false)
            }));
        }
    });
    Ok(window)
}

/// Shows the native window and tells a retained WebView to refresh its projection.
fn reveal(window: &WebviewWindow) -> tauri::Result<()> {
    window.show()?;
    if window.is_minimized()? {
        window.unminimize()?;
    }
    window.emit_to(WORKFLOWS_LABEL, WORKFLOWS_VISIBILITY_EVENT, true)?;
    window.set_focus()
}

/// Abre (o trae al frente) la ventana de workflows; con `target`, el workflow a mostrar.
///
/// Una ventana ya cargada recibe `workflows_open`; una nueva lo lleva en el
/// fragmento de la URL, porque su página todavía no escucha eventos.
pub fn open(app: &AppHandle, target: Option<&str>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(WORKFLOWS_LABEL) {
        reveal(&window)?;
        if let Some(id) = target {
            window.emit_to(
                WORKFLOWS_LABEL,
                WORKFLOWS_OPEN_EVENT,
                serde_json::json!({ "id": id }),
            )?;
        }
        return Ok(());
    }
    let app = app.clone();
    let target = target.map(str::to_owned);
    // WebView2 no puede crearse en el hilo del bucle de Windows.
    tauri::async_runtime::spawn_blocking(move || {
        report(build(&app, target.as_deref()).and_then(|window| reveal(&window)));
    });
    Ok(())
}

/// Abre la ventana de workflows desde el panel o desde ella misma.
///
/// `workflow_id` (opcional) es el workflow a mostrar; solo identifica, no se
/// ejecuta nada. Falla con `forbidden` desde otra ventana.
#[tauri::command]
pub async fn open_workflows(
    window: WebviewWindow,
    workflow_id: Option<String>,
) -> Result<(), String> {
    if ![PANEL_LABEL, WORKFLOWS_LABEL].contains(&window.label()) {
        return Err("forbidden".into());
    }
    open(window.app_handle(), workflow_id.as_deref()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_placement_below_the_minimum_or_offscreen_is_discarded() {
        let ok = Placement {
            x: 10,
            y: 20,
            width: 900,
            height: 600,
        };
        assert_eq!(sane(ok), Some(ok));
        assert_eq!(sane(Placement { width: 100, ..ok }), None);
        assert_eq!(sane(Placement { x: -32_000, ..ok }), None);
    }
}

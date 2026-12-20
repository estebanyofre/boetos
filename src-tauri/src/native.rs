use std::time::Duration;

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

pub struct Display {
    pub key: String,
    pub origin: Point,
    pub size: Point,
    pub work_origin: Point,
    pub work_size: Point,
    /// Native desktop coordinate units per CSS pixel.
    pub scale: f64,
    pub interval: Duration,
    /// Lado actual de la ventana del avatar en unidades nativas de este monitor (depende del
    /// tamaño elegido: 25/50/75/100 %), no el de la base.
    pub window: f64,
}

/// Lado actual de la ventana del avatar, en unidades nativas de un monitor con factor `scale`.
/// Se mide de la ventana real para que los límites de movimiento coincidan con su tamaño
/// (con el 50 % por defecto, usar el tamaño base dejaba un hueco al borde derecho e inferior).
pub fn window_extent(window: &tauri::WebviewWindow, scale: f64) -> f64 {
    let logical = window
        .outer_size()
        .map_or(crate::shell::AVATAR_SIZE, |size| {
            f64::from(size.width) / window.scale_factor().unwrap_or(1.0).max(f64::MIN_POSITIVE)
        });
    logical * scale
}

impl Display {
    pub fn window_size(&self) -> f64 {
        self.window
    }
}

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
}

impl Display {
    pub fn window_size(&self) -> f64 {
        crate::shell::AVATAR_SIZE * self.scale
    }
}

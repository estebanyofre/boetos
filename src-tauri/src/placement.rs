use std::{collections::BTreeMap, fs, io, path::PathBuf};

use tauri::WebviewWindow;

use crate::data_dir;
use crate::native::{self, Display, Point};

#[derive(Clone, Copy)]
pub enum Destination {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

pub struct Positions {
    path: PathBuf,
    saved: BTreeMap<String, Point>,
}

impl Positions {
    pub fn load(window: &WebviewWindow) -> Result<Self, String> {
        let path = data_dir::resolve(window)
            .map_err(|err| err.to_string())?
            .join("avatar-positions-v1.json");
        let saved = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log_warn!("posiciones del avatar inválidas: {error}");
                BTreeMap::new()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error.to_string()),
        };
        Ok(Self { path, saved })
    }

    pub fn restore(&self, display: &Display) -> Point {
        self.saved.get(&display.key).map_or_else(
            || destination(display, Destination::BottomRight),
            |offset| {
                constrain(
                    display,
                    Point {
                        x: display.work_origin.x + offset.x * display.scale,
                        y: display.work_origin.y + offset.y * display.scale,
                    },
                )
            },
        )
    }

    pub fn save(&mut self, display: &Display, point: Point) -> io::Result<()> {
        let mut saved = self.saved.clone();
        saved.insert(
            display.key.clone(),
            Point {
                x: (point.x - display.work_origin.x) / display.scale,
                y: (point.y - display.work_origin.y) / display.scale,
            },
        );
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("ruta de posiciones inválida"))?;
        fs::create_dir_all(parent)?;
        let temporary = self.path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec(&saved)?)?;
        fs::rename(&temporary, &self.path)?;
        self.saved = saved;
        Ok(())
    }
}

pub fn display_at(displays: &[Display], point: Point) -> Option<&Display> {
    displays.iter().min_by(|left, right| {
        fn distance(display: &Display, point: Point) -> f64 {
            let x = point
                .x
                .clamp(display.origin.x, display.origin.x + display.size.x);
            let y = point
                .y
                .clamp(display.origin.y, display.origin.y + display.size.y);
            (point.x - x).powi(2) + (point.y - y).powi(2)
        }
        distance(left, point).total_cmp(&distance(right, point))
    })
}

/// Monitor donde está el cursor. Con la sesión bloqueada Windows no informa el cursor (por ejemplo,
/// al abrir la app en un inicio de sesión automático): entonces vale el monitor de la ventana.
pub fn active_display(window: &WebviewWindow) -> Result<Display, String> {
    let displays = native::displays(window)?;
    let at = native::cursor()
        .or_else(|_| native::window_position(window).map(|(position, _)| position))?;
    let nearest = display_at(&displays, at).ok_or("No hay monitores disponibles")?;
    let key = nearest.key.clone();
    displays
        .into_iter()
        .find(|display| display.key == key)
        .ok_or("Monitor activo no disponible".into())
}

/// If the entire canvas fits, keep it inside the usable area. On small screens
/// center the overflow, rather than clamping against an inverted interval.
/// Fracción del lado de la ventana que puede quedar fuera del área útil (margen transparente).
const EDGE_BLEED: f64 = 0.05;

pub fn constrain(display: &Display, point: Point) -> Point {
    let size = display.window_size();
    // El personaje no llena su ventana (tiene un margen transparente): se deja que la ventana
    // sobresalga ese margen para que el dibujo llegue hasta el borde de la pantalla.
    let bleed = size * EDGE_BLEED;
    let axis = |start: f64, length: f64, coordinate: f64| {
        let (start, length) = (start - bleed, length + 2.0 * bleed);
        let end = start + length - size;
        if end >= start {
            coordinate.clamp(start, end)
        } else {
            (start + end) / 2.0
        }
    };
    Point {
        x: axis(display.work_origin.x, display.work_size.x, point.x),
        y: axis(display.work_origin.y, display.work_size.y, point.y),
    }
}

pub fn destination(display: &Display, destination: Destination) -> Point {
    let size = display.window_size();
    let margin = 16.0 * display.scale;
    let left = display.work_origin.x + margin;
    let top = display.work_origin.y + margin;
    let right = display.work_origin.x + display.work_size.x - size - margin;
    let bottom = display.work_origin.y + display.work_size.y - size - margin;
    let point = match destination {
        Destination::TopLeft => Point { x: left, y: top },
        Destination::TopRight => Point { x: right, y: top },
        Destination::BottomLeft => Point { x: left, y: bottom },
        Destination::BottomRight => Point {
            x: right,
            y: bottom,
        },
        Destination::Center => Point {
            x: (left + right) / 2.0,
            y: (top + bottom) / 2.0,
        },
    };
    constrain(display, point)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn display(window: f64) -> Display {
        Display {
            key: "test".into(),
            origin: Point { x: 0.0, y: 0.0 },
            size: Point {
                x: 1920.0,
                y: 1080.0,
            },
            work_origin: Point { x: 0.0, y: 0.0 },
            work_size: Point {
                x: 1920.0,
                y: 1040.0,
            },
            scale: 1.0,
            interval: Duration::from_millis(16),
            window,
        }
    }

    /// Con el avatar al 50 % (ventana de 128 px) debe poder llegar hasta el borde derecho
    /// y el inferior del área útil; el límite es el lado real de la ventana, no el de la base.
    #[test]
    fn a_smaller_avatar_reaches_the_bottom_and_right_edges() {
        let far = Point {
            x: 5000.0,
            y: 5000.0,
        };
        for window in [128.0, 256.0] {
            let bleed = window * EDGE_BLEED;
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            let end = constrain(&display(window), far);
            assert!(close(end.x, 1920.0 - window + bleed) && close(end.y, 1040.0 - window + bleed));
            let start = constrain(&display(window), Point { x: -50.0, y: -50.0 });
            assert!(close(start.x, -bleed) && close(start.y, -bleed));
        }
    }
}

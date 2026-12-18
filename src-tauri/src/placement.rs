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
                eprintln!("Boetos: posiciones del avatar inválidas: {error}");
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

pub fn active_display(window: &WebviewWindow) -> Result<Display, String> {
    let displays = native::displays(window)?;
    let cursor = native::cursor()?;
    let nearest = display_at(&displays, cursor).ok_or("No hay monitores disponibles")?;
    let key = nearest.key.clone();
    displays
        .into_iter()
        .find(|display| display.key == key)
        .ok_or("Monitor activo no disponible".into())
}

/// If the entire canvas fits, keep it inside the usable area. On small screens
/// center the overflow, rather than clamping against an inverted interval.
pub fn constrain(display: &Display, point: Point) -> Point {
    let size = display.window_size();
    let axis = |start: f64, length: f64, coordinate: f64| {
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

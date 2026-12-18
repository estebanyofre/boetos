use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tauri::{Emitter, LogicalSize, Manager, WebviewWindow, ipc::Channel};

use crate::{
    contract::{
        AVATAR_SCALE_EVENT, AvatarPoint, AvatarScaleEvent, GESTURE_CANCELLED, GESTURE_CLICK,
        GESTURE_DRAG_STARTED, GESTURE_HANG_STARTED, GESTURE_RELEASED, GestureEvent,
        GestureVelocity, HitRegion,
    },
    native::{self, Display, Point},
    placement::{self, Positions},
    shell,
};

const DRAG_THRESHOLD: f64 = 6.0;
const HANG_AFTER: Duration = Duration::from_millis(500);
const VELOCITY_INTERVAL: Duration = Duration::from_nanos(16_666_667);

/// Margen (px lógicos) para salir de la silueta: al cursor ya sobre el avatar
/// hay que alejarse un poco más para dejarlo, y así el borde no parpadea.
#[cfg(any(target_os = "windows", test))]
const HYSTERESIS_PX: f64 = 4.0;

/// Tamaños del avatar, en porcentaje de la base. 50 % por defecto.
pub const AVATAR_SIZES: [u32; 4] = [25, 50, 75, 100];
pub const DEFAULT_SIZE_PERCENT: u32 = 50;

/// Convierte `percent`, relativo al tamaño base, al lado de la ventana en
/// píxeles lógicos. Usar el mismo cálculo al arrancar y al redimensionar
/// evita que el tamaño elegido cambie tras reiniciar o al cambiar de DPI.
pub fn size_css(percent: u32) -> f64 {
    shell::AVATAR_SIZE * f64::from(percent) / 100.0
}

/// Lee el porcentaje guardado en la sección `shell` de las preferencias
/// (`{"avatar_size_percent": 25|50|75|100}`); cualquier otra cosa es 50 %.
pub fn parse_size_percent(shell_section: &serde_json::Value) -> u32 {
    let percent = shell_section
        .get("avatar_size_percent")
        .and_then(serde_json::Value::as_u64)
        .map(|value| u32::try_from(value).unwrap_or(u32::MAX));
    percent
        .filter(|percent| AVATAR_SIZES.contains(percent))
        .unwrap_or(DEFAULT_SIZE_PERCENT)
}

pub struct Avatar {
    runtime: Mutex<AvatarRuntime>,
    positions: Mutex<Positions>,
}

struct AvatarRuntime {
    gesture: Option<Gesture>,
    mask: Vec<HitRegion>,
    visible: bool,
    /// Porcentaje vigente sobre la base; también vive en las preferencias.
    size_percent: u32,
    /// Posición y tamaño de la ventana en píxeles físicos, más el factor DPI.
    origin: Point,
    size: (f64, f64),
    scale: f64,
}

impl AvatarRuntime {
    /// Estado inicial: con el tamaño por defecto ya resuelto.
    fn empty() -> Self {
        Self {
            size_percent: DEFAULT_SIZE_PERCENT,
            origin: Point { x: 0.0, y: 0.0 },
            size: (0.0, 0.0),
            scale: 0.0,
            gesture: None,
            mask: Vec::new(),
            visible: false,
        }
    }
}

/// Vista del estado del avatar para el sondeo del puntero (ver `native`).
#[cfg(any(target_os = "windows", test))]
#[derive(Clone)]
pub struct PointerSnapshot {
    pub visible: bool,
    #[cfg(target_os = "windows")]
    pub holding: bool,
    pub mask: Vec<HitRegion>,
    pub scale: f64,
    pub origin: Point,
}

struct FrameLoop {
    active: AtomicBool,
    pending: AtomicBool,
    interval: AtomicU64,
}

struct Gesture {
    frames: Arc<FrameLoop>,
    displays: Vec<Display>,
    origin: Point,
    grip: AvatarPoint,
    initial_scale: f64,
    started: Instant,
    last_velocity: (Instant, Point),
    last_valid: Point,
    phase: Phase,
    velocity: Channel<GestureVelocity>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pressed,
    Dragged,
    Held,
}

impl Phase {
    fn advance(self, distance: f64, elapsed: Duration) -> Self {
        if elapsed >= HANG_AFTER {
            Self::Held
        } else if self == Self::Pressed && distance > DRAG_THRESHOLD {
            Self::Dragged
        } else {
            self
        }
    }
}

impl Avatar {
    pub fn new(window: &WebviewWindow) -> Result<Self, String> {
        Ok(Self {
            positions: Mutex::new(Positions::load(window)?),
            runtime: Mutex::new(AvatarRuntime::empty()),
        })
    }
}

pub fn set_visible(window: &WebviewWindow, visible: bool) -> Result<(), String> {
    let avatar = window.state::<Avatar>();
    if visible {
        native::show_avatar(window)?;
    } else {
        native::hide_avatar(window)?;
    }
    avatar.runtime.lock().map_err(|e| e.to_string())?.visible = visible;
    if !visible {
        cancel(window);
    }
    // Al ocultar, el puntero pasa detrás de inmediato; al mostrar decide el sondeo.
    if !visible {
        native::set_click_through(window, true)?;
    }
    shell::emit_visibility(window, visible).map_err(|e| e.to_string())
}

pub fn place(
    window: &WebviewWindow,
    destination: Option<placement::Destination>,
) -> Result<(), String> {
    cancel(window);
    let display = placement::active_display(window)?;
    let avatar = window.state::<Avatar>();
    let mut positions = avatar.positions.lock().map_err(|e| e.to_string())?;
    let point = destination.map_or_else(
        || positions.restore(&display),
        |destination| placement::destination(&display, destination),
    );
    native::move_window(window, point)?;
    if destination.is_some() {
        positions.save(&display, point).map_err(|e| e.to_string())?;
    }
    update_window_metrics(window)
}

/// Punto sobre una elipse de la máscara, con un margen de holgura por región.
fn contains_loose(mask: &[HitRegion], point: AvatarPoint, margin: f64) -> bool {
    mask.iter().any(|region| {
        let x = (point.x - (region.x - margin)) / (region.width + margin * 2.0) * 2.0 - 1.0;
        let y = (point.y - (region.y - margin)) / (region.height + margin * 2.0) * 2.0 - 1.0;
        x * x + y * y <= 1.0
    })
}

fn contains(mask: &[HitRegion], point: AvatarPoint) -> bool {
    contains_loose(mask, point, 0.0)
}

/// Decide si el cursor debe interactuar con el avatar sin recortar su dibujo.
///
/// `snapshot` aporta el origen, la escala y la máscara de la ventana; `cursor`
/// está en píxeles físicos de pantalla. `was_over` amplía el margen de salida
/// para evitar alternar el paso de clics repetidamente en el borde.
/// Devuelve `false` si el avatar está oculto o la escala no es utilizable.
#[cfg(any(target_os = "windows", test))]
pub fn over_silhouette(snapshot: &PointerSnapshot, cursor: Point, was_over: bool) -> bool {
    if !snapshot.visible || snapshot.scale <= 0.0 {
        return false;
    }
    let point = AvatarPoint {
        x: (cursor.x - snapshot.origin.x) / snapshot.scale,
        y: (cursor.y - snapshot.origin.y) / snapshot.scale,
    };
    let margin = if was_over { HYSTERESIS_PX } else { 0.0 };
    contains_loose(&snapshot.mask, point, margin)
}

/// Porcentaje vigente del avatar, para marcar el submenú de tamaños.
pub fn current_size_percent(window: &WebviewWindow) -> u32 {
    window
        .try_state::<Avatar>()
        .and_then(|avatar| {
            avatar
                .runtime
                .lock()
                .ok()
                .map(|runtime| runtime.size_percent)
        })
        .unwrap_or(DEFAULT_SIZE_PERCENT)
}

/// Estado para el sondeo del puntero; barato de clonar a 30 Hz.
#[cfg(target_os = "windows")]
pub fn pointer_snapshot(window: &WebviewWindow) -> Option<PointerSnapshot> {
    let avatar = window.try_state::<Avatar>()?;
    let runtime = avatar.runtime.lock().ok()?;
    Some(PointerSnapshot {
        visible: runtime.visible,
        holding: runtime.gesture.is_some(),
        mask: runtime.mask.clone(),
        scale: runtime.scale,
        origin: runtime.origin,
    })
}

/// Guarda posición/tamaño/DPI actuales; la llaman los eventos de la ventana y
/// el arranque. El sondeo lee estos valores sin tocar el hilo principal.
pub fn update_window_metrics(window: &WebviewWindow) -> Result<(), String> {
    let (position, scale) = native::window_position(window)?;
    let size = window.outer_size().map_err(|err| err.to_string())?;
    let avatar = window.state::<Avatar>();
    let mut runtime = avatar.runtime.lock().map_err(|e| e.to_string())?;
    runtime.origin = position;
    runtime.size = (f64::from(size.width), f64::from(size.height));
    runtime.scale = scale;
    Ok(())
}

/// Cambia el tamaño del avatar desde la bandeja: redimensiona la ventana,
/// ajusta la posición al monitor, avisa a la interfaz (el arte escala completo)
/// y persiste la elección en la sección `shell` de las preferencias.
///
/// `window` es la ventana del avatar y `percent` debe ser uno de
/// [`AVATAR_SIZES`]. Cancela el agarre antes de cambiar de tamaño para no
/// reutilizar un punto de agarre de la escala anterior. Devuelve un error ante
/// un porcentaje inválido o un fallo al redimensionar o recolocar la ventana;
/// el guardado es asíncrono y sus fallos se registran por separado.
pub fn set_avatar_size(window: &WebviewWindow, percent: u32) -> Result<(), String> {
    if !AVATAR_SIZES.contains(&percent) {
        return Err(format!("Tamaño del avatar inválido: {percent}%"));
    }
    cancel(window);
    let size = size_css(percent);
    window
        .set_size(LogicalSize::new(size, size))
        .map_err(|e| e.to_string())?;
    window
        .state::<Avatar>()
        .runtime
        .lock()
        .map_err(|e| e.to_string())?
        .size_percent = percent;
    // Mantener el avatar dentro del monitor tras el cambio de tamaño.
    let display = placement::active_display(window)?;
    let (position, _) = native::window_position(window)?;
    native::move_window(window, placement::constrain(&display, position))?;
    update_window_metrics(window)?;
    if let Err(error) = window.emit(AVATAR_SCALE_EVENT, AvatarScaleEvent { percent, size }) {
        eprintln!("Boetos: evento {AVATAR_SCALE_EVENT}: {error}");
    }
    persist_size(window.app_handle(), percent);
    shell::sync_avatar_size_menu(window.app_handle(), percent);
    Ok(())
}

/// Fija el porcentaje inicial (la ventana ya nace con ese tamaño).
pub fn init_size(window: &WebviewWindow, percent: u32) {
    if let Some(avatar) = window.try_state::<Avatar>()
        && let Ok(mut runtime) = avatar.runtime.lock()
    {
        runtime.size_percent = percent;
    }
}

/// Persiste la elección sin bloquear la interfaz; un fallo solo se informa.
fn persist_size(app: &tauri::AppHandle, percent: u32) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let patch = boetos_tasks::PreferencesPatch {
            shell: Some(serde_json::json!({ "avatar_size_percent": percent })),
            ..boetos_tasks::PreferencesPatch::default()
        };
        if let Err(error) = app
            .state::<crate::task_ipc::DesktopTasks>()
            .preferences()
            .update(&patch)
            .await
        {
            eprintln!("Boetos: no se pudo guardar el tamaño del avatar: {error}");
        }
    });
}

/// Guarda las regiones interactivas del avatar sin aplicarlas al render.
///
/// `mask` describe el área de clic en coordenadas lógicas locales de `window`.
/// Una lista vacía deja pasar los clics fuera de un gesto activo. Devuelve un
/// error si la geometría no es válida o no se puede actualizar el estado.
pub fn set_mask(window: &WebviewWindow, mask: Vec<HitRegion>) -> Result<(), String> {
    if mask.len() > 32
        || mask.iter().any(|region| {
            ![region.x, region.y, region.width, region.height]
                .iter()
                .all(|value| value.is_finite())
                || region.x.abs() > shell::AVATAR_SIZE
                || region.y.abs() > shell::AVATAR_SIZE
                || region.width > shell::AVATAR_SIZE * 2.0
                || region.height > shell::AVATAR_SIZE * 2.0
                || region.width <= 0.0
                || region.height <= 0.0
        })
    {
        return Err("Máscara del avatar inválida".into());
    }
    // Sólo se guarda: el click-through lo decide el sondeo con la silueta.
    window
        .state::<Avatar>()
        .runtime
        .lock()
        .map_err(|e| e.to_string())?
        .mask = mask;
    Ok(())
}

pub fn begin(
    window: &WebviewWindow,
    grip: AvatarPoint,
    velocity: Channel<GestureVelocity>,
) -> Result<(), String> {
    let (position, scale) = native::window_position(window)?;
    let origin = Point {
        x: position.x + grip.x * scale,
        y: position.y + grip.y * scale,
    };
    let displays = native::displays(window)?;
    let display = placement::display_at(&displays, origin).ok_or("El gesto requiere un monitor")?;
    let frames = Arc::new(FrameLoop {
        active: AtomicBool::new(true),
        pending: AtomicBool::new(false),
        interval: AtomicU64::new(display.interval.as_nanos() as u64),
    });
    let now = Instant::now();
    let last_valid = placement::constrain(display, position);
    let avatar = window.state::<Avatar>();
    {
        let mut runtime = avatar.runtime.lock().map_err(|e| e.to_string())?;
        if !runtime.visible || runtime.gesture.is_some() || !contains(&runtime.mask, grip) {
            return Err("El gesto debe empezar sobre el avatar visible".into());
        }
        runtime.gesture = Some(Gesture {
            frames: frames.clone(),
            displays,
            origin,
            grip,
            initial_scale: scale,
            started: now,
            last_velocity: (now, origin),
            last_valid,
            phase: Phase::Pressed,
            velocity,
        });
    }
    if let Err(error) = update_window_metrics(window) {
        cancel(window);
        return Err(error);
    }
    // Durante el gesto la ventana recibe el puntero; el sondeo retoma el control al soltar.
    if let Err(error) = native::set_click_through(window, false) {
        cancel(window);
        return Err(error);
    }
    let window = window.clone();
    let worker_window = window.clone();
    let worker = thread::Builder::new()
        .name("avatar-gesture".into())
        .spawn(move || {
            while frames.active.load(Ordering::Relaxed) {
                if !frames.pending.swap(true, Ordering::AcqRel) {
                    let frame_window = worker_window.clone();
                    let frame = Arc::clone(&frames);
                    if worker_window
                        .run_on_main_thread(move || {
                            if frame.active.load(Ordering::Acquire) {
                                tick(&frame_window);
                            }
                            frame.pending.store(false, Ordering::Release);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                thread::sleep(Duration::from_nanos(
                    frames.interval.load(Ordering::Relaxed),
                ));
            }
        });
    if let Err(error) = worker {
        cancel(&window);
        return Err(error.to_string());
    }
    Ok(())
}

/// Avanza el agarre de `window` en el hilo del shell: mantiene el ancla lógica
/// bajo el cursor físico con el DPI vigente del avatar. El monitor del cursor
/// determina la frecuencia y el límite de colocación; al soltar, guarda la
/// posición válida. Escape, cursor inaccesible o fallos de movimiento cancelan.
fn tick(window: &WebviewWindow) {
    let (pressed, escape) = native::buttons();
    let (Ok(cursor), false) = (native::cursor(), escape) else {
        cancel(window);
        return;
    };
    let avatar = window.state::<Avatar>();
    let (point, event, grip, failed) = {
        let Ok(mut runtime) = avatar.runtime.lock() else {
            return;
        };
        // Al cruzar el borde, el cursor puede cambiar de monitor antes que el HWND.
        let window_scale = runtime.scale;
        let Some(gesture) = runtime.gesture.as_mut() else {
            return;
        };
        let now = Instant::now();
        let distance = (cursor.x - gesture.origin.x).hypot(cursor.y - gesture.origin.y)
            / gesture.initial_scale;
        let phase = gesture
            .phase
            .advance(distance, now.duration_since(gesture.started));
        let event = match (gesture.phase, phase) {
            (Phase::Pressed, Phase::Dragged) => Some(GESTURE_DRAG_STARTED),
            (Phase::Pressed | Phase::Dragged, Phase::Held) => Some(GESTURE_HANG_STARTED),
            _ => None,
        };
        gesture.phase = phase;
        let Some(display) = placement::display_at(&gesture.displays, cursor) else {
            return;
        };
        gesture
            .frames
            .interval
            .store(display.interval.as_nanos() as u64, Ordering::Relaxed);
        let point = (phase != Phase::Pressed).then_some(Point {
            x: cursor.x - gesture.grip.x * window_scale,
            y: cursor.y - gesture.grip.y * window_scale,
        });
        if let Some(point) = point {
            gesture.last_valid = placement::constrain(display, point);
        }
        let (last_time, last_cursor) = gesture.last_velocity;
        let elapsed = now.duration_since(last_time);
        let failed = if point.is_some() && pressed && elapsed >= VELOCITY_INTERVAL {
            gesture.last_velocity = (now, cursor);
            let seconds = elapsed.as_secs_f64() * display.scale;
            gesture
                .velocity
                .send(GestureVelocity {
                    x: (cursor.x - last_cursor.x) / seconds,
                    y: (cursor.y - last_cursor.y) / seconds,
                })
                .is_err()
        } else {
            false
        };
        (point, event, gesture.grip, failed)
    };
    if failed {
        cancel(window);
        return;
    }
    if let Some(event) = event {
        send_event(window, event, grip);
    }
    if !pressed {
        finish(window, Some(cursor));
    } else if let Some(point) = point
        && let Err(error) = native::move_window(window, point)
    {
        eprintln!("Boetos: movimiento del avatar: {error}");
        cancel(window);
    }
}

pub fn cancel(window: &WebviewWindow) {
    finish(window, None);
}

fn finish(window: &WebviewWindow, release: Option<Point>) {
    let Some(avatar) = window.try_state::<Avatar>() else {
        return;
    };
    let gesture = avatar
        .runtime
        .lock()
        .ok()
        .and_then(|mut runtime| runtime.gesture.take());
    let Some(gesture) = gesture else { return };
    gesture.frames.active.store(false, Ordering::Release);
    let mut event = GESTURE_CANCELLED;
    if release.is_some() && gesture.phase == Phase::Pressed {
        event = GESTURE_CLICK;
    } else if gesture.phase != Phase::Pressed {
        if let Err(error) = native::move_window(window, gesture.last_valid) {
            eprintln!("Boetos: posición final del avatar: {error}");
        } else if let Some(cursor) = release
            && let Some(display) = placement::display_at(&gesture.displays, cursor)
        {
            event = GESTURE_RELEASED;
            if let Ok(mut positions) = avatar.positions.lock()
                && let Err(error) = positions.save(display, gesture.last_valid)
            {
                eprintln!("Boetos: no se guardó la posición del avatar: {error}");
            }
        }
    }
    // Al soltar decide de nuevo el sondeo del puntero (silueta con histéresis).
    send_event(window, event, gesture.grip);
    if event == GESTURE_CLICK
        && let Err(error) = shell::open_panel(window.app_handle())
    {
        eprintln!("Boetos: no se pudo abrir el panel: {error}");
    }
}

fn send_event(window: &WebviewWindow, event: &str, grip: AvatarPoint) {
    if let Err(error) = window.emit_to(window.label(), event, GestureEvent { grip }) {
        eprintln!("Boetos: evento {event}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_at_threshold_does_not_start_drag() {
        assert!(Phase::Pressed.advance(6.0, Duration::from_millis(20)) == Phase::Pressed);
    }

    #[test]
    fn a_drag_held_for_500ms_switches_to_the_hang_pose() {
        assert!(Phase::Dragged.advance(7.0, HANG_AFTER) == Phase::Held);
    }

    #[test]
    fn avatar_sizes_and_defaults_match_the_contract() {
        assert_eq!(size_css(DEFAULT_SIZE_PERCENT), 128.0);
        assert_eq!(size_css(100), 256.0);
        assert_eq!(size_css(25), 64.0);
        assert!(!AVATAR_SIZES.contains(&30));
        assert_eq!(
            parse_size_percent(&serde_json::json!({})),
            DEFAULT_SIZE_PERCENT
        );
        assert_eq!(
            parse_size_percent(&serde_json::json!({ "avatar_size_percent": 75 })),
            75
        );
        for wrong in [0, 30, 60, 125, 1000] {
            assert_eq!(
                parse_size_percent(&serde_json::json!({ "avatar_size_percent": wrong })),
                DEFAULT_SIZE_PERCENT
            );
        }
    }

    #[test]
    fn the_silhouette_test_holds_the_cursor_inside_with_hysteresis() {
        let snapshot = PointerSnapshot {
            visible: true,
            #[cfg(target_os = "windows")]
            holding: false,
            mask: vec![HitRegion {
                x: 64.0,
                y: 64.0,
                width: 128.0,
                height: 128.0,
            }],
            scale: 1.0,
            origin: Point {
                x: 1000.0,
                y: 500.0,
            },
        };
        // Centro de la elipse.
        let center = Point {
            x: 1128.0,
            y: 588.0,
        };
        assert!(over_silhouette(&snapshot, center, false));
        // Borde derecho de la elipse, en el eje central (histéresis radial de 4 px).
        let edge_x = 1000.0 + 64.0 + 128.0;
        let edge = |offset: f64| Point {
            x: edge_x + offset,
            y: 500.0 + 128.0, // eje central de la elipse
        };
        assert!(!over_silhouette(&snapshot, edge(1.0), false));
        // Ya dentro: +2 px fuera del borde no suelta el avatar...
        assert!(over_silhouette(&snapshot, edge(2.0), true));
        // ...pero +8 px sí.
        assert!(!over_silhouette(&snapshot, edge(8.0), true));
        // Oculto nunca recibe; sin escala tampoco.
        assert!(!over_silhouette(
            &PointerSnapshot {
                visible: false,
                ..snapshot.clone()
            },
            center,
            false
        ));
        assert!(!over_silhouette(
            &PointerSnapshot {
                scale: 0.0,
                ..snapshot
            },
            center,
            false
        ));
    }
}

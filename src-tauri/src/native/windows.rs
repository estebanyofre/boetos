use std::{cell::RefCell, mem::size_of, time::Duration};

use tauri::{Manager, WebviewWindow, menu::Menu};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW},
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetCursorPos, MA_NOACTIVATE, WM_CANCELMODE, WM_MOUSEACTIVATE, WM_NCDESTROY,
        },
    },
};

use super::{Display, Point};

thread_local! {
    static AVATAR: RefCell<Option<WebviewWindow>> = const { RefCell::new(None) };
}

pub fn install(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|err| err.to_string())?.0;
    AVATAR.with_borrow_mut(|avatar| *avatar = Some(window.clone()));
    // SAFETY: The avatar HWND is valid and install runs on its owning thread.
    if unsafe { SetWindowSubclass(hwnd, Some(avatar_proc), 1, 0) } == 0 {
        AVATAR.with_borrow_mut(|avatar| *avatar = None);
        return Err("No se pudo instalar el controlador de ventana del avatar".into());
    }
    Ok(())
}

unsafe extern "system" fn avatar_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_CANCELMODE => {
            if let Some(window) = AVATAR.with_borrow(Clone::clone) {
                crate::gesture::cancel(&window);
            }
        }
        WM_NCDESTROY => {
            AVATAR.with_borrow_mut(|avatar| *avatar = None);
            // SAFETY: The callback belongs to this HWND and is being removed
            // before its native window is destroyed.
            unsafe { RemoveWindowSubclass(hwnd, Some(avatar_proc), id) };
        }
        _ => (),
    }
    // SAFETY: Pass the live message to the next procedure.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub fn cursor() -> Result<Point, String> {
    let mut cursor = POINT::default();
    // SAFETY: GetCursorPos writes to our initialized POINT.
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(Point {
        x: f64::from(cursor.x),
        y: f64::from(cursor.y),
    })
}

pub fn buttons() -> (bool, bool) {
    // SAFETY: Both virtual key codes are valid. Only the current-state bit is
    // used; the event-history bit is not reliable across processes.
    unsafe {
        (
            GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0,
            GetAsyncKeyState(i32::from(VK_ESCAPE)) < 0,
        )
    }
}

pub fn window_position(window: &WebviewWindow) -> Result<(Point, f64), String> {
    let position = window.inner_position().map_err(|err| err.to_string())?;
    let scale = window.scale_factor().map_err(|err| err.to_string())?;
    Ok((
        Point {
            x: f64::from(position.x),
            y: f64::from(position.y),
        },
        scale,
    ))
}

pub fn move_window(window: &WebviewWindow, position: Point) -> Result<(), String> {
    window
        .set_position(tauri::PhysicalPosition::new(
            position.x.round() as i32,
            position.y.round() as i32,
        ))
        .map_err(|err| err.to_string())
}

pub fn show_avatar(window: &WebviewWindow) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())
}

pub fn hide_avatar(window: &WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

pub fn display_visible(window: &WebviewWindow) -> Result<bool, String> {
    window.is_visible().map_err(|e| e.to_string())
}

/// `ignore = true` deja pasar el puntero a lo que hay detrás. La ventana nunca
/// cambia de forma: el click-through lo decide el sondeo de abajo, así el
/// render nunca se recorta ni queda un rectángulo expuesto al arrastrar.
pub fn set_click_through(window: &WebviewWindow, ignore: bool) -> Result<(), String> {
    window
        .set_ignore_cursor_events(ignore)
        .map_err(|e| e.to_string())
}

/// Sondeo del puntero sobre la silueta (30 Hz, como GiaAgents): sólo consulta
/// la posición del cursor y aplica el estilo cuando la decisión cambia. Sin
/// `holding`, la ventana ignora el puntero salvo que el cursor esté sobre el
/// personaje; durante el gesto siempre lo recibe. `GetCursorPos` no necesita
/// una ventana activa: en cuanto la ventana ignora el puntero deja de recibir
/// sus eventos, así que un `mouseenter` de la interfaz no puede decidir esto.
pub fn spawn_pointer_poll(window: WebviewWindow) {
    let spawned = std::thread::Builder::new()
        .name("avatar-pointer".into())
        .spawn(move || {
            let mut applied: Option<bool> = None;
            let mut was_over = false;
            loop {
                std::thread::sleep(Duration::from_millis(33));
                let Some(snapshot) = crate::gesture::pointer_snapshot(&window) else {
                    return;
                };
                let ignore = if !snapshot.visible {
                    was_over = false;
                    true
                } else if snapshot.holding {
                    false
                } else {
                    let Ok(cursor) = cursor() else {
                        continue;
                    };
                    let over = crate::gesture::over_silhouette(&snapshot, cursor, was_over);
                    was_over = over;
                    !over
                };
                if applied != Some(ignore) && set_click_through(&window, ignore).is_ok() {
                    applied = Some(ignore);
                }
            }
        });
    if let Err(error) = spawned {
        log_warn!("no se pudo vigilar el puntero del avatar: {error}");
    }
}

pub fn show_context_menu(window: &WebviewWindow) -> Result<(), String> {
    let app = window.app_handle();
    let build = || -> tauri::Result<()> {
        let menu = Menu::with_items(
            app,
            &[
                &crate::shell::item(app, "hide-avatar", "Ocultar avatar")?,
                &crate::shell::places_menu(app)?,
                &crate::shell::item(app, "open-panel", "Abrir panel")?,
            ],
        )?;
        window.popup_menu(&menu)
    };
    build().map_err(|e| e.to_string())
}

pub fn displays(window: &WebviewWindow) -> Result<Vec<Display>, String> {
    let monitors = window.available_monitors().map_err(|err| err.to_string())?;
    Ok(monitors
        .into_iter()
        .map(|monitor| {
            let work = monitor.work_area();
            let origin = Point {
                x: f64::from(monitor.position().x),
                y: f64::from(monitor.position().y),
            };
            let name = monitor
                .name()
                .cloned()
                .unwrap_or_else(|| format!("{},{}", origin.x, origin.y));
            Display {
                interval: refresh_interval(&name),
                key: name,
                origin,
                size: Point {
                    x: f64::from(monitor.size().width),
                    y: f64::from(monitor.size().height),
                },
                work_origin: Point {
                    x: f64::from(work.position.x),
                    y: f64::from(work.position.y),
                },
                work_size: Point {
                    x: f64::from(work.size.width),
                    y: f64::from(work.size.height),
                },
                scale: monitor.scale_factor(),
                window: crate::native::window_extent(window, monitor.scale_factor()),
            }
        })
        .collect())
}

fn refresh_interval(display_name: &str) -> Duration {
    let name: Vec<_> = display_name.encode_utf16().chain([0]).collect();
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: The device name is null-terminated and the mode buffer reports
    // its own size as required by the API.
    let read = unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) };
    let refresh_rate = if read != 0 && mode.dmDisplayFrequency > 1 {
        mode.dmDisplayFrequency
    } else {
        60
    };
    Duration::from_secs_f64(1.0 / f64::from(refresh_rate))
}

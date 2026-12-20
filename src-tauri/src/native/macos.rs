use std::{cell::RefCell, time::Duration};

use muda::ContextMenu;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSFloatingWindowLevel, NSPanel, NSResponder, NSScreen,
    NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSString};
use tauri::WebviewWindow;

use super::{Display, Point};

thread_local! {
    static PANEL: RefCell<Option<Retained<AvatarPanel>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "BoetosAvatarPanel"]
    struct AvatarPanel;

    impl AvatarPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool { false }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool { false }
    }
);

// Core Graphics combined session input state; only Escape is queried, while a
// gesture is active. No event tap or keyboard monitor is installed.
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
}

pub fn install(window: &WebviewWindow) -> Result<(), String> {
    let main = MainThreadMarker::new().ok_or("La ventana AppKit requiere el hilo principal")?;
    let raw = window.ns_window().map_err(|err| err.to_string())?;
    // SAFETY: Tauri supplies the native NSWindow owned by this live window,
    // and we run on the AppKit thread.
    let owner = unsafe { raw.cast::<NSWindow>().as_ref() }.ok_or("NSWindow no disponible")?;
    let view = owner
        .contentView()
        .ok_or("WebView del avatar no disponible")?;
    // SAFETY: Initialize our NSPanel subclass normally with the content rect
    // of the borderless owner. No runtime class replacement is involved.
    let panel: Retained<AvatarPanel> = unsafe {
        msg_send![
            AvatarPanel::alloc(main),
            initWithContentRect: owner.frame(),
            styleMask: NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    // Retain the Tauri window as the IPC owner, but put its view in the
    // NSPanel so the WindowServer gives it the nonactivating panel behavior.
    owner.setContentView(Some(&NSView::new(main)));
    panel.setContentView(Some(&view));
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    panel.setHidesOnDeactivate(false);
    panel.setFloatingPanel(true);
    panel.setLevel(NSFloatingWindowLevel);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(true);
    panel.setMovable(false);
    // SAFETY: The thread-local Retained owns the panel, so closing it must
    // not cause AppKit to release that ownership.
    unsafe { panel.setReleasedWhenClosed(false) };
    PANEL.with_borrow_mut(|current| *current = Some(panel));
    Ok(())
}

fn panel() -> Result<Retained<AvatarPanel>, String> {
    PANEL
        .with_borrow(Clone::clone)
        .ok_or_else(|| "NSPanel del avatar no disponible".into())
}

pub fn cursor() -> Result<Point, String> {
    let location = NSEvent::mouseLocation();
    Ok(Point {
        x: location.x,
        y: -location.y,
    })
}

pub fn buttons() -> (bool, bool) {
    // SAFETY: 0 is kCGEventSourceStateCombinedSessionState, 53 is Escape.
    (NSEvent::pressedMouseButtons() & 1 != 0, unsafe {
        CGEventSourceKeyState(0, 53)
    })
}

pub fn window_position(_window: &WebviewWindow) -> Result<(Point, f64), String> {
    let frame = panel()?.frame();
    Ok((
        Point {
            x: frame.origin.x,
            y: -frame.origin.y - frame.size.height,
        },
        1.0,
    ))
}

pub fn move_window(_window: &WebviewWindow, position: Point) -> Result<(), String> {
    let native = panel()?;
    let origin = NSPoint::new(position.x, -position.y - native.frame().size.height);
    native.setFrameOrigin(origin);
    Ok(())
}

pub fn show_avatar(_window: &WebviewWindow) -> Result<(), String> {
    panel()?.orderFrontRegardless();
    Ok(())
}

pub fn hide_avatar(_window: &WebviewWindow) -> Result<(), String> {
    panel()?.orderOut(None);
    Ok(())
}

pub fn display_visible(_window: &WebviewWindow) -> Result<bool, String> {
    Ok(panel()?.isVisible())
}

/// macOS delega el hit-test a los píxeles transparentes del compositor; el
/// sondeo del puntero es cosa de Windows. Aquí sólo se respetan los cambios
/// forzados (oculto o gesto en curso).
pub fn set_click_through(window: &WebviewWindow, ignore: bool) -> Result<(), String> {
    window
        .set_ignore_cursor_events(ignore)
        .map_err(|e| e.to_string())
}

pub fn spawn_pointer_poll(_window: WebviewWindow) {
    // Sin sondeo en macOS: NSPanel no activable y el compositor deciden el
    // paso del puntero (limitación documentada en src-tauri/README.md).
}

pub fn show_context_menu(_window: &WebviewWindow) -> Result<(), String> {
    let view = panel()?
        .contentView()
        .ok_or("WebView del avatar no disponible")?;
    let item = |id, title| muda::MenuItem::with_id(id, title, true, None);
    let places = muda::Submenu::new("Mover avatar", true);
    for (id, title) in crate::shell::PLACES {
        places.append(&item(id, title)).map_err(|e| e.to_string())?;
    }
    let menu = muda::Menu::with_items(&[
        &item("hide-avatar", "Ocultar avatar"),
        &places,
        &item("open-panel", "Abrir panel"),
    ])
    .map_err(|e| e.to_string())?;
    // SAFETY: The view belongs to the visible NSPanel and the call is on the
    // AppKit thread. The menu only uses it during its synchronous display.
    unsafe { menu.show_context_menu_for_nsview(Retained::as_ptr(&view).cast_mut().cast(), None) };
    Ok(())
}

pub fn displays(window: &WebviewWindow) -> Result<Vec<Display>, String> {
    let main =
        MainThreadMarker::new().ok_or("Las pantallas de AppKit requieren el hilo principal")?;
    Ok(NSScreen::screens(main)
        .iter()
        .map(|screen| {
            let frame = screen.frame();
            let work = screen.visibleFrame();
            let name = screen.localizedName();
            let key = NSString::from_str("NSScreenNumber");
            let device = screen.deviceDescription();
            let id = device.objectForKey(&key).map_or_else(
                || name.to_string(),
                |number| {
                    // SAFETY: Every NSObject returns an NSString from description.
                    let description: Retained<NSString> =
                        unsafe { msg_send![&*number, description] };
                    description.to_string()
                },
            );
            let refresh = if screen.respondsToSelector(objc2::sel!(maximumFramesPerSecond)) {
                screen.maximumFramesPerSecond().max(1)
            } else {
                60
            };
            Display {
                key: id,
                origin: Point {
                    x: frame.origin.x,
                    y: -frame.origin.y - frame.size.height,
                },
                size: Point {
                    x: frame.size.width,
                    y: frame.size.height,
                },
                work_origin: Point {
                    x: work.origin.x,
                    y: -work.origin.y - work.size.height,
                },
                work_size: Point {
                    x: work.size.width,
                    y: work.size.height,
                },
                scale: 1.0,
                interval: Duration::from_secs_f64(1.0 / refresh as f64),
                window: crate::native::window_extent(window, 1.0),
            }
        })
        .collect())
}

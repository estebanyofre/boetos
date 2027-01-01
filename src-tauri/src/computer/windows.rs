//! [`Screen`] sobre UI Automation de Windows. Actúa con los patrones de accesibilidad de cada
//! elemento: no mueve el mouse ni manda teclas, así que mover el mouse queda libre como corte.

use uiautomation::{
    UIAutomation, UIElement,
    patterns::{
        UIExpandCollapsePattern, UIInvokePattern, UISelectionItemPattern, UITogglePattern,
        UIValuePattern,
    },
    types::Handle,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT},
    System::{
        StationsAndDesktops::{
            CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop, SwitchDesktop,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
        WindowsAndMessaging::{
            EnumWindows, GetCursorPos, GetForegroundWindow, GetWindowRect, GetWindowTextW,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        },
    },
};

use super::{Area, Element, MAX_ELEMENTS, Screen, Window};

/// Cuántos nodos se recorren como máximo, se listen o no.
const MAX_VISITED: usize = 2000;
const MAX_DEPTH: usize = 20;

pub(crate) struct System;

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
    // SAFETY: `data` es el `Vec` que `windows` mantiene vivo durante toda la enumeración.
    let found = unsafe { &mut *(data as *mut Vec<isize>) };
    found.push(hwnd as isize);
    1
}

fn program_of(pid: u32) -> Option<String> {
    // SAFETY: Se pide solo consultar; el handle se cierra antes de salir.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..length as usize]).to_lowercase();
        let file = path.rsplit('\\').next()?;
        Some(file.strip_suffix(".exe").unwrap_or(file).to_owned())
    }
}

fn describe(handle: isize) -> Option<Window> {
    let hwnd = handle as HWND;
    // SAFETY: Consultas sobre un HWND; si ya no existe devuelven cero.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return None;
        }
        let mut title = [0u16; 512];
        let length = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if length <= 0 || pid == std::process::id() || GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        Some(Window {
            handle,
            program: program_of(pid)?,
            title: String::from_utf16_lossy(&title[..length as usize]),
            area: Area {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
        })
    }
}

fn open(window: &Window) -> Result<(UIAutomation, UIElement), String> {
    let automation = UIAutomation::new().map_err(|e| e.to_string())?;
    let root = automation
        .element_from_handle(Handle::from(window.handle))
        .map_err(|_| "La ventana ya no está.".to_owned())?;
    Ok((automation, root))
}

/// Recorre la ventana y llama a `visit` con cada elemento hasta que devuelva `false`.
fn walk(window: &Window, mut visit: impl FnMut(UIElement) -> bool) -> Result<(), String> {
    let (automation, root) = open(window)?;
    let walker = automation
        .get_control_view_walker()
        .map_err(|e| e.to_string())?;
    let mut stack = vec![(root, 0)];
    let mut seen = 0;
    while let Some((element, depth)) = stack.pop() {
        seen += 1;
        if seen > MAX_VISITED {
            break;
        }
        if depth < MAX_DEPTH {
            let mut children = Vec::new();
            let mut next = walker.get_first_child(&element);
            while let Ok(child) = next {
                next = walker.get_next_sibling(&child);
                children.push((child, depth + 1));
                if children.len() >= MAX_VISITED {
                    break;
                }
            }
            stack.extend(children.into_iter().rev());
        }
        if !visit(element) {
            break;
        }
    }
    Ok(())
}

fn read(element: &UIElement) -> Option<Element> {
    if element.is_offscreen().unwrap_or(false) {
        return None;
    }
    let password = element.is_password().unwrap_or(true);
    let role = format!("{:?}", element.get_control_type().ok()?).to_lowercase();
    let name = element.get_name().unwrap_or_default();
    let usable = element.get_pattern::<UIInvokePattern>().is_ok()
        || element.get_pattern::<UIValuePattern>().is_ok()
        || element.get_pattern::<UISelectionItemPattern>().is_ok()
        || element.get_pattern::<UITogglePattern>().is_ok()
        || element.get_pattern::<UIExpandCollapsePattern>().is_ok();
    // Lo que no se puede tocar solo interesa si dice algo.
    if !usable && name.trim().is_empty() && !password {
        return None;
    }
    let rect = element.get_bounding_rectangle().ok()?;
    Some(Element {
        key: element.get_runtime_id().ok()?,
        role,
        name,
        enabled: element.is_enabled().unwrap_or(false),
        password,
        area: Area {
            left: rect.get_left(),
            top: rect.get_top(),
            right: rect.get_right(),
            bottom: rect.get_bottom(),
        },
    })
}

fn find(window: &Window, key: &[i32]) -> Result<UIElement, String> {
    let mut found = None;
    walk(window, |element| {
        if element.get_runtime_id().is_ok_and(|id| id == key) {
            found = Some(element);
        }
        found.is_none()
    })?;
    found.ok_or_else(|| "El elemento ya no está.".to_owned())
}

impl Screen for System {
    fn windows(&self) -> Vec<Window> {
        let mut handles: Vec<isize> = Vec::new();
        // SAFETY: La devolución de llamada solo usa el vector mientras dura esta llamada.
        unsafe { EnumWindows(Some(collect), &mut handles as *mut _ as LPARAM) };
        // En el orden de las ventanas: la primera de un programa es la de adelante.
        handles.into_iter().filter_map(describe).collect()
    }

    fn foreground(&self) -> Option<Window> {
        // SAFETY: Consulta sin requisitos; puede no haber ninguna.
        describe(unsafe { GetForegroundWindow() } as isize)
    }

    fn elements(&self, window: &Window) -> Result<Vec<Element>, String> {
        let mut out = Vec::new();
        walk(window, |element| {
            out.extend(read(&element));
            out.len() < MAX_ELEMENTS
        })?;
        Ok(out)
    }

    fn click(&self, window: &Window, key: &[i32]) -> Result<(), String> {
        let element = find(window, key)?;
        let failed = |e: uiautomation::Error| format!("Windows no pudo hacerlo: {e}");
        if let Ok(pattern) = element.get_pattern::<UIInvokePattern>() {
            pattern.invoke().map_err(failed)
        } else if let Ok(pattern) = element.get_pattern::<UITogglePattern>() {
            pattern.toggle().map_err(failed)
        } else if let Ok(pattern) = element.get_pattern::<UISelectionItemPattern>() {
            pattern.select().map_err(failed)
        } else if let Ok(pattern) = element.get_pattern::<UIExpandCollapsePattern>() {
            pattern.expand().map_err(failed)
        } else {
            Err("Ese elemento no admite un clic por accesibilidad.".into())
        }
    }

    fn type_text(&self, window: &Window, key: &[i32], text: &str) -> Result<(), String> {
        let element = find(window, key)?;
        if element.is_password().unwrap_or(true) {
            return Err("Nunca se escribe en campos de contraseña.".into());
        }
        element
            .get_pattern::<UIValuePattern>()
            .map_err(|_| "Ese elemento no admite escribir por accesibilidad.".to_owned())?
            .set_value(text)
            .map_err(|e| format!("Windows no pudo escribir: {e}"))
    }

    fn locked(&self) -> bool {
        // SAFETY: El escritorio abierto se cierra enseguida; falla en UAC y en el bloqueo.
        unsafe {
            let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
            if desktop.is_null() {
                return true;
            }
            let active = SwitchDesktop(desktop) != 0;
            CloseDesktop(desktop);
            !active
        }
    }

    fn cursor(&self) -> (i32, i32) {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `point` es válido durante la llamada.
        unsafe { GetCursorPos(&mut point) };
        (point.x, point.y)
    }

    fn escape_down(&self) -> bool {
        // SAFETY: Consulta de teclado sin requisitos.
        unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) as u16 & 0x8000 != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Programa de prueba propio: botón, casilla, campo y contraseña. Necesita sesión gráfica.
    const FORM: &str = "Add-Type -AssemblyName System.Windows.Forms;\
        $f=New-Object Windows.Forms.Form; $f.Text='Boetos prueba de accesibilidad';\
        $t=New-Object Windows.Forms.TextBox; $t.AccessibleName='Nota'; $t.Top=10; $f.Controls.Add($t);\
        $p=New-Object Windows.Forms.TextBox; $p.AccessibleName='Clave'; $p.UseSystemPasswordChar=$true; $p.Top=40; $f.Controls.Add($p);\
        $b=New-Object Windows.Forms.Button; $b.Text='Saludar'; $b.Top=70; $b.Add_Click({$t.Text='saludado'}); $f.Controls.Add($b);\
        $f.TopMost=$true; [void]$f.ShowDialog()";

    #[test]
    #[ignore = "abre una ventana real: cargo test -p boetos --lib --locked computer -- --ignored"]
    fn reads_clicks_and_types_in_a_real_window() {
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", FORM])
            .spawn()
            .unwrap();
        let screen = System;
        let mut window = None;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            window = screen
                .windows()
                .into_iter()
                .find(|w| w.title == "Boetos prueba de accesibilidad");
            if window.is_some() {
                break;
            }
        }
        let result = std::panic::catch_unwind(|| {
            let window = window.expect("no apareció la ventana de prueba");
            std::thread::sleep(std::time::Duration::from_millis(500));
            let elements = screen.elements(&window).unwrap();
            let named = |name: &str| elements.iter().find(|e| e.name == name).cloned().unwrap();
            assert!(named("Clave").password);
            assert!(screen.type_text(&window, &named("Clave").key, "x").is_err());
            screen
                .type_text(&window, &named("Nota").key, "hola")
                .unwrap();
            screen.click(&window, &named("Saludar").key).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            let (automation, _) = open(&window).unwrap();
            drop(automation);
            let field = find(&window, &named("Nota").key).unwrap();
            let value = field
                .get_pattern::<UIValuePattern>()
                .unwrap()
                .get_value()
                .unwrap();
            assert_eq!(value, "saludado");
        });
        let _ = child.kill();
        let _ = child.wait();
        result.unwrap();
    }
}

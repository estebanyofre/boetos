//! Los tres atajos globales: cuál rige, cómo se cambia y si el sistema lo aceptó (TK #202).
//!
//! Rige la variable de entorno; si no está, lo que la persona guardó (`shortcuts.json` en el
//! directorio de datos) y, si no, el valor de fábrica. Un texto vacío deja la acción sin atajo.
//! No son parte del [`settings_registry`](crate::settings_registry): el agente no los cambia.
//!
//! Los comandos son síncronos a propósito: corren en el hilo principal, el mismo donde el
//! complemento registra los atajos, así que el candado no puede cruzarse con esa espera.

use std::{collections::BTreeMap, env, path::PathBuf, str::FromStr, sync::Mutex};

use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::{
    contract::{PANEL_LABEL, ShortcutAction, ShortcutSource, ShortcutView},
    data_dir,
};

type Reply<T> = Result<T, &'static str>;

const ACTIONS: [ShortcutAction; 3] = [
    ShortcutAction::Panel,
    ShortcutAction::Move,
    ShortcutAction::Talk,
];

/// Nombre con el que la acción se guarda en disco.
fn key(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::Panel => "panel",
        ShortcutAction::Move => "move",
        ShortcutAction::Talk => "talk",
    }
}

/// Atajo de fábrica de la acción.
fn factory(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::Panel => "CommandOrControl+Shift+Space",
        ShortcutAction::Move => "CommandOrControl+Shift+Alt+Space",
        // Mantener apretado para dictar; al soltar, el mensaje se envía.
        ShortcutAction::Talk => "CommandOrControl+Shift+M",
    }
}

fn variable(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::Panel => "BOETOS_PANEL_SHORTCUT",
        ShortcutAction::Move => "BOETOS_MOVE_SHORTCUT",
        ShortcutAction::Talk => "BOETOS_TALK_SHORTCUT",
    }
}

/// Lo que el sistema operativo hace con un atajo; las pruebas lo simulan.
pub(crate) trait Registrar {
    /// Toma `accelerator` para `action`; `false` si el sistema no lo da.
    fn register(&self, action: ShortcutAction, accelerator: &str) -> bool;
    fn unregister(&self, accelerator: &str);
}

#[derive(Default)]
struct Slot {
    env: Option<String>,
    stored: Option<String>,
    registered: bool,
}

impl Slot {
    fn effective(&self, action: ShortcutAction) -> &str {
        self.env
            .as_deref()
            .or(self.stored.as_deref())
            .unwrap_or(factory(action))
    }
}

/// Estado de los tres atajos, en el orden de [`ACTIONS`].
pub(crate) struct Shortcuts {
    file: PathBuf,
    slots: [Slot; 3],
    suspended: bool,
}

/// Una combinación sirve como atajo global si lleva Ctrl, Alt o ⌘/Windows, o es una tecla de
/// función: sin eso le quitaría esa tecla a todos los programas.
fn parse(accelerator: &str) -> Option<Shortcut> {
    let shortcut = Shortcut::from_str(accelerator).ok()?;
    let function = shortcut
        .key
        .to_string()
        .strip_prefix('F')
        .is_some_and(|n| n.parse::<u8>().is_ok());
    let modified = shortcut
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER);
    (function || modified).then_some(shortcut)
}

fn same(a: &str, b: &str) -> bool {
    match (Shortcut::from_str(a), Shortcut::from_str(b)) {
        (Ok(a), Ok(b)) => a.id() == b.id(),
        _ => false,
    }
}

impl Shortcuts {
    /// Lee lo guardado; un archivo ausente o roto, o una combinación que no sirve, deja el
    /// valor de fábrica. `env` sigue el orden de [`ACTIONS`].
    pub(crate) fn open(file: PathBuf, env: [Option<String>; 3]) -> Self {
        let mut saved: BTreeMap<String, String> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut env = env.into_iter();
        let slots = ACTIONS.map(|action| Slot {
            env: env.next().flatten(),
            stored: saved
                .remove(key(action))
                .filter(|value| value.is_empty() || parse(value).is_some()),
            registered: false,
        });
        Self {
            file,
            slots,
            suspended: false,
        }
    }

    /// Toma los atajos asignados al arrancar; lo que falla queda a la vista en [`view`](Self::view).
    pub(crate) fn register_all(&mut self, system: &dyn Registrar) {
        for (action, slot) in ACTIONS.into_iter().zip(&mut self.slots) {
            let accelerator = slot.effective(action).to_owned();
            slot.registered = !accelerator.is_empty() && system.register(action, &accelerator);
        }
    }

    pub(crate) fn view(&self) -> Vec<ShortcutView> {
        ACTIONS
            .into_iter()
            .zip(&self.slots)
            .map(|(action, slot)| ShortcutView {
                action,
                accelerator: slot.effective(action).to_owned(),
                source: match (&slot.env, &slot.stored) {
                    (Some(_), _) => ShortcutSource::Env,
                    (None, Some(_)) => ShortcutSource::Custom,
                    (None, None) => ShortcutSource::Default,
                },
                registered: slot.registered,
            })
            .collect()
    }

    /// Cambia un atajo: `None` vuelve al de fábrica y `""` lo deja sin asignar. El nuevo se toma
    /// antes de soltar el anterior, así un error deja todo como estaba.
    ///
    /// # Errores
    /// `env` si lo fija una variable de entorno, `invalid`, `duplicate` si lo usa otra acción,
    /// `busy` si el sistema no lo da y `storage` si no se pudo guardar.
    pub(crate) fn set(
        &mut self,
        system: &dyn Registrar,
        action: ShortcutAction,
        value: Option<String>,
    ) -> Reply<()> {
        self.resume(system);
        let at = ACTIONS.iter().position(|a| *a == action).ok_or("invalid")?;
        if self.slots[at].env.is_some() {
            return Err("env");
        }
        let next = value.as_deref().unwrap_or(factory(action)).to_owned();
        if !next.is_empty() {
            if parse(&next).is_none() {
                return Err("invalid");
            }
            let used = ACTIONS
                .into_iter()
                .zip(&self.slots)
                .any(|(other, slot)| other != action && same(slot.effective(other), &next));
            if used {
                return Err("duplicate");
            }
        }
        let previous = self.slots[at].effective(action).to_owned();
        let held = self.slots[at].registered;
        let keep = held && same(&previous, &next);
        if !keep && !next.is_empty() && !system.register(action, &next) {
            return Err("busy");
        }
        let before = std::mem::replace(&mut self.slots[at].stored, value);
        if let Err(error) = self.save() {
            log_warn!("atajos: no se pudieron guardar: {error}");
            self.slots[at].stored = before;
            if !keep && !next.is_empty() {
                system.unregister(&next);
            }
            return Err("storage");
        }
        if held && !keep {
            system.unregister(&previous);
        }
        self.slots[at].registered = !next.is_empty();
        Ok(())
    }

    /// Suelta los atajos mientras el panel captura una combinación: si no, el sistema se la
    /// quedaría y la persona no podría ni apretar la actual ni saber que otra acción la usa.
    pub(crate) fn suspend(&mut self, system: &dyn Registrar) {
        if self.suspended {
            return;
        }
        for (action, slot) in ACTIONS.into_iter().zip(&self.slots) {
            if slot.registered {
                system.unregister(slot.effective(action));
            }
        }
        self.suspended = true;
    }

    /// Vuelve a tomar lo que [`suspend`](Self::suspend) soltó.
    pub(crate) fn resume(&mut self, system: &dyn Registrar) {
        if !std::mem::take(&mut self.suspended) {
            return;
        }
        for (action, slot) in ACTIONS.into_iter().zip(&mut self.slots) {
            if slot.registered {
                slot.registered = system.register(action, slot.effective(action));
            }
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let saved: BTreeMap<_, _> = ACTIONS
            .into_iter()
            .zip(&self.slots)
            .filter_map(|(action, slot)| Some((key(action), slot.stored.as_deref()?)))
            .collect();
        std::fs::write(&self.file, serde_json::to_string_pretty(&saved)?)
    }
}

struct System<'a>(&'a AppHandle);

impl Registrar for System<'_> {
    fn register(&self, action: ShortcutAction, accelerator: &str) -> bool {
        let result = self
            .0
            .global_shortcut()
            .on_shortcut(accelerator, move |app, _, event| {
                crate::shell::shortcut(app, action, event.state() == ShortcutState::Pressed);
            });
        result
            .map_err(|error| log_warn!("atajos: no se registró «{accelerator}»: {error}"))
            .is_ok()
    }

    fn unregister(&self, accelerator: &str) {
        crate::shell::report(self.0.global_shortcut().unregister(accelerator));
    }
}

type Store = Mutex<Shortcuts>;

/// Lee lo guardado y toma los atajos.
pub(crate) fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let file = data_dir::resolve(app)?.join("shortcuts.json");
    let mut shortcuts = Shortcuts::open(file, ACTIONS.map(|a| env::var(variable(a)).ok()));
    shortcuts.register_all(&System(app));
    app.manage(Mutex::new(shortcuts));
    Ok(())
}

/// Retoma los atajos si una captura quedó abierta (el panel perdió el foco o se ocultó).
pub(crate) fn resume(app: &AppHandle) {
    if let Some(store) = app.try_state::<Store>()
        && let Ok(mut shortcuts) = store.lock()
    {
        shortcuts.resume(&System(app));
    }
}

fn panel(window: &WebviewWindow) -> Reply<()> {
    if window.label() == PANEL_LABEL {
        Ok(())
    } else {
        Err("forbidden")
    }
}

/// Los tres atajos y si el sistema los aceptó (solo panel).
#[tauri::command]
pub fn get_shortcuts(window: WebviewWindow, store: State<'_, Store>) -> Reply<Vec<ShortcutView>> {
    panel(&window)?;
    Ok(store.lock().map_err(|_| "storage")?.view())
}

/// Cambia un atajo y devuelve los tres (solo panel). `accelerator` ausente vuelve al de
/// fábrica y vacío lo deja sin asignar; los errores son los de [`Shortcuts::set`].
#[tauri::command]
pub fn set_shortcut(
    window: WebviewWindow,
    app: AppHandle,
    store: State<'_, Store>,
    action: ShortcutAction,
    accelerator: Option<String>,
) -> Reply<Vec<ShortcutView>> {
    panel(&window)?;
    let mut shortcuts = store.lock().map_err(|_| "storage")?;
    shortcuts.set(&System(&app), action, accelerator)?;
    Ok(shortcuts.view())
}

/// Suelta (`active`) o retoma los atajos mientras el panel captura uno nuevo (solo panel).
#[tauri::command]
pub fn capture_shortcut(
    window: WebviewWindow,
    app: AppHandle,
    store: State<'_, Store>,
    active: bool,
) -> Reply<()> {
    panel(&window)?;
    let mut shortcuts = store.lock().map_err(|_| "storage")?;
    if active {
        shortcuts.suspend(&System(&app));
    } else {
        shortcuts.resume(&System(&app));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Sistema falso: recuerda lo tomado y rechaza lo que «usa otro programa».
    #[derive(Default)]
    struct Fake {
        held: RefCell<Vec<String>>,
        taken: Vec<&'static str>,
    }

    impl Registrar for Fake {
        fn register(&self, _: ShortcutAction, accelerator: &str) -> bool {
            let mut held = self.held.borrow_mut();
            let free = !self.taken.iter().any(|t| same(t, accelerator))
                && !held.iter().any(|h| same(h, accelerator));
            if free {
                held.push(accelerator.to_owned());
            }
            free
        }

        fn unregister(&self, accelerator: &str) {
            self.held.borrow_mut().retain(|h| !same(h, accelerator));
        }
    }

    impl Fake {
        fn holds(&self, accelerator: &str) -> bool {
            self.held.borrow().iter().any(|h| same(h, accelerator))
        }
    }

    fn temp() -> PathBuf {
        env::temp_dir().join(format!("boetos-shortcuts-{}.json", uuid::Uuid::new_v4()))
    }

    fn started(file: PathBuf, env: [Option<String>; 3], system: &Fake) -> Shortcuts {
        let mut shortcuts = Shortcuts::open(file, env);
        shortcuts.register_all(system);
        shortcuts
    }

    const NEW: &str = "Control+Alt+KeyB";

    #[test]
    fn the_environment_wins_over_the_saved_value_and_the_factory_one() {
        let file = temp();
        std::fs::write(
            &file,
            r#"{"panel":"Control+Alt+KeyP","move":"Control+Alt+KeyO"}"#,
        )
        .unwrap();
        let system = Fake::default();
        let mut shortcuts = started(
            file.clone(),
            [Some("Control+Alt+KeyE".into()), None, None],
            &system,
        );
        let view = shortcuts.view();
        assert_eq!(
            view.iter()
                .map(|v| (v.accelerator.as_str(), v.source, v.registered))
                .collect::<Vec<_>>(),
            [
                ("Control+Alt+KeyE", ShortcutSource::Env, true),
                ("Control+Alt+KeyO", ShortcutSource::Custom, true),
                (factory(ShortcutAction::Talk), ShortcutSource::Default, true),
            ]
        );
        assert_eq!(
            shortcuts.set(&system, ShortcutAction::Panel, Some(NEW.into())),
            Err("env")
        );
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_change_applies_at_once_survives_a_restart_and_can_be_undone_or_cleared() {
        let file = temp();
        let system = Fake::default();
        let mut shortcuts = started(file.clone(), Default::default(), &system);
        shortcuts
            .set(&system, ShortcutAction::Panel, Some(NEW.into()))
            .unwrap();
        assert!(system.holds(NEW));
        assert!(!system.holds(factory(ShortcutAction::Panel)));
        shortcuts
            .set(&system, ShortcutAction::Talk, Some(String::new()))
            .unwrap();
        assert!(!system.holds(factory(ShortcutAction::Talk)));

        let again = Fake::default();
        let mut reopened = started(file.clone(), Default::default(), &again);
        assert_eq!(reopened.view()[0].accelerator, NEW);
        assert_eq!(reopened.view()[2].accelerator, "");
        assert!(!reopened.view()[2].registered);
        reopened.set(&again, ShortcutAction::Panel, None).unwrap();
        assert!(again.holds(factory(ShortcutAction::Panel)));
        assert!(!again.holds(NEW));
        assert_eq!(reopened.view()[0].source, ShortcutSource::Default);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn busy_repeated_and_invalid_combinations_keep_the_previous_one() {
        let file = temp();
        let system = Fake {
            taken: vec![NEW],
            ..Fake::default()
        };
        let mut shortcuts = started(file.clone(), Default::default(), &system);
        for (value, code) in [
            (NEW, "busy"),
            ("CommandOrControl+Shift+KeyM", "duplicate"),
            ("Shift+KeyA", "invalid"),
            ("KeyA", "invalid"),
            ("Control+Nada", "invalid"),
        ] {
            assert_eq!(
                shortcuts.set(&system, ShortcutAction::Panel, Some(value.into())),
                Err(code),
                "{value}"
            );
        }
        assert!(system.holds(factory(ShortcutAction::Panel)));
        assert_eq!(
            shortcuts.view()[0].accelerator,
            factory(ShortcutAction::Panel)
        );
        // Una tecla de función sirve sola, y la combinación actual se puede volver a elegir.
        shortcuts
            .set(&system, ShortcutAction::Panel, Some("F8".into()))
            .unwrap();
        shortcuts
            .set(&system, ShortcutAction::Panel, Some("F8".into()))
            .unwrap();
        assert!(system.holds("F8"));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_save_failure_returns_to_the_previous_shortcut() {
        let system = Fake::default();
        // La carpeta no existe: escribir falla.
        let mut shortcuts = started(temp().join("no/existe.json"), Default::default(), &system);
        assert_eq!(
            shortcuts.set(&system, ShortcutAction::Panel, Some(NEW.into())),
            Err("storage")
        );
        assert!(!system.holds(NEW));
        assert!(system.holds(factory(ShortcutAction::Panel)));
    }

    #[test]
    fn a_shortcut_that_failed_at_startup_shows_and_can_be_retried() {
        let file = temp();
        let mut system = Fake {
            taken: vec!["CommandOrControl+Shift+Space"],
            ..Fake::default()
        };
        let mut shortcuts = started(file.clone(), Default::default(), &system);
        assert!(!shortcuts.view()[0].registered);
        system.taken.clear();
        shortcuts.set(&system, ShortcutAction::Panel, None).unwrap();
        assert!(shortcuts.view()[0].registered);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn capturing_releases_the_shortcuts_and_saving_takes_them_back() {
        let file = temp();
        let system = Fake::default();
        let mut shortcuts = started(file.clone(), Default::default(), &system);
        shortcuts.suspend(&system);
        assert!(system.held.borrow().is_empty());
        shortcuts.suspend(&system);
        shortcuts.resume(&system);
        assert_eq!(system.held.borrow().len(), 3);
        shortcuts.suspend(&system);
        assert_eq!(
            shortcuts.set(&system, ShortcutAction::Panel, Some("Shift+KeyA".into())),
            Err("invalid")
        );
        assert_eq!(system.held.borrow().len(), 3);
        let _ = std::fs::remove_file(file);
    }
}

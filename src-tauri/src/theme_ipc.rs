//! Temas de personaje: lectura para avatar y panel, administración solo del panel.
//!
//! El host valida cada carpeta de `<datos>\themes\` (ver `themes.rs`) y entrega al
//! frontend solo temas ya validados. Cada operación vuelve a leer el disco: son
//! pocos archivos pequeños y así lo que la persona edita a mano se refleja sin
//! reiniciar. Tras cambiar algo se emite `theme_changed` a ambas ventanas.

use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::{
    contract::{
        AVATAR_LABEL, PANEL_LABEL, THEME_EVENT, ThemeAction, ThemeEffectView, ThemeEllipseView,
        ThemeListView, ThemePaletteView, ThemeView, ThemeWarningView, WORKFLOWS_LABEL,
    },
    data_dir,
    themes::{self, Effect, Theme},
};

type Reply<T> = Result<T, &'static str>;

/// Estado del módulo: dónde están los datos.
pub struct ThemeService {
    data: PathBuf,
}

/// Registra el servicio y crea la carpeta de temas para que la persona la encuentre.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let data = data_dir::resolve(app)?;
    if let Err(error) = std::fs::create_dir_all(data.join(themes::THEMES_DIR)) {
        log_warn!("temas: no se pudo crear la carpeta: {error}");
    }
    app.manage(ThemeService { data });
    Ok(())
}

fn effect(e: &Effect) -> ThemeEffectView {
    ThemeEffectView {
        kind: serde_json::to_value(e.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "fade".into()),
        color: e.color.clone(),
        particles: e.particles,
        duration_ms: e.duration_ms,
    }
}

fn view(theme: &Theme) -> ThemeView {
    let m = &theme.manifest;
    let p = &m.palette;
    ThemeView {
        id: theme.id.clone(),
        builtin: theme.builtin,
        name: m.name.clone(),
        greeting: m.greeting.clone(),
        palette: ThemePaletteView {
            base: p.base.clone(),
            surface: p.surface.clone(),
            line: p.line.clone(),
            ink: p.ink.clone(),
            muted: p.muted.clone(),
            accent: p.accent.clone(),
            accent_ink: p.accent_ink.clone(),
            bar: p.bar.clone(),
            hover: p.hover.clone(),
            active: p.active.clone(),
            raised: p.raised.clone(),
            raised_hover: p.raised_hover.clone(),
            outline: p.outline.clone(),
            field: p.field.clone(),
        },
        appear: effect(&m.vfx.appear),
        vanish: effect(&m.vfx.vanish),
        pitch: m.sound.pitch,
        wave: m.sound.wave.clone(),
        silhouette: m
            .silhouette
            .iter()
            .map(|e| ThemeEllipseView {
                x: e.x,
                y: e.y,
                width: e.width,
                height: e.height,
            })
            .collect(),
        svg: theme.svg.clone(),
    }
}

impl ThemeService {
    /// Ids de los temas válidos instalados, en el orden de la lista.
    pub(crate) fn ids(&self) -> Vec<String> {
        themes::all_themes(&self.data)
            .0
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    /// El tema vigente completo (ADR-0021: también lo pide un celular vinculado). `None` si ni
    /// el integrado se puede leer.
    pub(crate) fn current(&self) -> Option<Theme> {
        let (all, _) = themes::all_themes(&self.data);
        let saved = themes::read_default(&self.data);
        themes::default_theme(&all, saved.as_deref()).cloned()
    }

    /// Id del tema por defecto vigente.
    pub(crate) fn default_id(&self) -> Option<String> {
        self.list().ok().map(|list| list.default_id)
    }

    /// Fija el tema por defecto y avisa a avatar y panel. `invalid` si el id no existe.
    pub(crate) fn set_default(&self, app: &AppHandle, id: &str) -> Reply<()> {
        themes::write_default(&self.data, id).map_err(|error| {
            log_warn!("temas: no se pudo fijar {id}: {error}");
            "invalid"
        })?;
        notify(app);
        Ok(())
    }

    fn list(&self) -> Reply<ThemeListView> {
        let (all, warnings) = themes::all_themes(&self.data);
        let saved = themes::read_default(&self.data);
        let default = themes::default_theme(&all, saved.as_deref()).ok_or("storage")?;
        Ok(ThemeListView {
            default_id: default.id.clone(),
            themes: all.iter().map(view).collect(),
            warnings: warnings
                .into_iter()
                .map(|w| {
                    log_warn!("tema omitido {}: {}", w.id, w.reason);
                    ThemeWarningView {
                        id: w.id,
                        reason: w.reason,
                    }
                })
                .collect(),
        })
    }
}

fn notify(app: &AppHandle) {
    for label in [AVATAR_LABEL, PANEL_LABEL, WORKFLOWS_LABEL] {
        let _ = app.emit_to(label, THEME_EVENT, ());
    }
}

/// Tema por defecto vigente. Lo usan avatar y panel al arrancar y ante `theme_changed`.
///
/// Si el guardado desapareció o es inválido, devuelve el integrado. Falla con
/// `denied` desde otra ventana y `storage` si ni el integrado se puede leer.
#[tauri::command]
pub async fn get_active_theme(
    window: WebviewWindow,
    service: tauri::State<'_, ThemeService>,
) -> Reply<ThemeView> {
    if ![AVATAR_LABEL, PANEL_LABEL, WORKFLOWS_LABEL].contains(&window.label()) {
        return Err("denied");
    }
    let list = service.list()?;
    list.themes
        .into_iter()
        .find(|t| t.id == list.default_id)
        .ok_or("storage")
}

/// Administra los temas (solo panel) y devuelve la lista vigente con sus avisos.
///
/// Errores estables: `denied` (no es el panel), `invalid` (id inexistente o
/// borrado no permitido, como un tema integrado), `storage` (disco) y
/// `unavailable` (el sistema no pudo abrir la carpeta).
#[tauri::command]
pub async fn theme_manage(
    window: WebviewWindow,
    app: AppHandle,
    service: tauri::State<'_, ThemeService>,
    request: ThemeAction,
) -> Reply<ThemeListView> {
    if window.label() != PANEL_LABEL {
        return Err("denied");
    }
    match request {
        ThemeAction::List => {}
        ThemeAction::Reload => notify(&app),
        ThemeAction::SetDefault { id } => {
            themes::write_default(&service.data, &id).map_err(|e| {
                log_warn!("temas: no se pudo fijar {id}: {e}");
                "invalid"
            })?;
            notify(&app);
        }
        ThemeAction::Delete { id } => {
            themes::delete_user_theme(&service.data, &id).map_err(|e| {
                log_warn!("temas: no se pudo borrar {id}: {e}");
                "invalid"
            })?;
            notify(&app);
        }
        ThemeAction::OpenDir => open_dir(&service.data.join(themes::THEMES_DIR))?,
    }
    service.list()
}

/// Abre una carpeta en el explorador del sistema, sin esperar a que cierre.
fn open_dir(dir: &std::path::Path) -> Reply<()> {
    std::fs::create_dir_all(dir).map_err(|_| "storage")?;
    #[cfg(target_os = "windows")]
    let program = "explorer";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            log_warn!("temas: no se pudo abrir la carpeta: {error}");
            "unavailable"
        })
}

//! Temas de personaje: carpetas de datos (JSON + SVG) que cambian el avatar, los
//! colores de la app, el efecto de inicio y el sonido, sin tocar el programa.
//!
//! Este módulo no depende de Tauri: lee y valida carpetas. Hay temas integrados
//! (empaquetados en el binario, no se pueden borrar) y temas de la persona en
//! `<datos>\themes\<id>\` (`theme.json` + `character.svg`). Un tema inválido se
//! omite y se informa como aviso; nunca impide arrancar. Un tema no contiene
//! código: el SVG se valida de forma conservadora y se rechaza si trae scripts,
//! manejadores `on*` o referencias externas.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Identificador del tema integrado que se usa si no hay otro por defecto.
pub(crate) const FALLBACK_ID: &str = "boetos-robot";
/// Carpeta (dentro de los datos) donde viven los temas de la persona.
pub(crate) const THEMES_DIR: &str = "themes";
/// Archivo (dentro de los datos) con el id del tema por defecto.
pub(crate) const DEFAULT_FILE: &str = "theme.default";

const MANIFEST_FILE: &str = "theme.json";
const CHARACTER_FILE: &str = "character.svg";
const MAX_MANIFEST_BYTES: u64 = 16 * 1024;
const MAX_SVG_BYTES: u64 = 512 * 1024;
const MAX_USER_THEMES: usize = 50;
const MAX_ID_CHARS: usize = 40;
const MAX_NAME_CHARS: usize = 60;
const MAX_PARTICLES: u32 = 24;
const MAX_SILHOUETTE: usize = 12;

/// Temas empaquetados: `(id, theme.json, character.svg)`. El robot integrado lo dibuja
/// el frontend y no trae SVG; los demás personajes sí, y se validan igual que los de la persona.
const BUILTIN: &[(&str, &str, Option<&str>)] = &[
    (
        FALLBACK_ID,
        include_str!("../themes/boetos-robot/theme.json"),
        None,
    ),
    (
        "alien-burbuja",
        include_str!("../themes/alien-burbuja/theme.json"),
        Some(include_str!("../themes/alien-burbuja/character.svg")),
    ),
    (
        "astronauta-naranja",
        include_str!("../themes/astronauta-naranja/theme.json"),
        Some(include_str!("../themes/astronauta-naranja/character.svg")),
    ),
    (
        "criatura-rosa",
        include_str!("../themes/criatura-rosa/theme.json"),
        Some(include_str!("../themes/criatura-rosa/character.svg")),
    ),
    (
        "robot-verde",
        include_str!("../themes/robot-verde/theme.json"),
        Some(include_str!("../themes/robot-verde/character.svg")),
    ),
];

/// Efecto de presencia disponible; el conjunto es fijo (no hay código de terceros).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EffectKind {
    Ring,
    Burst,
    Bubbles,
    Glitch,
    Fade,
}

/// Un efecto de aparecer o desaparecer.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Effect {
    pub kind: EffectKind,
    /// Color `#rgb` o `#rrggbb`.
    pub color: String,
    /// De 0 a 24 partículas.
    pub particles: u32,
    /// De 150 a 2000 ms.
    pub duration_ms: u32,
}

/// Efectos de presencia del personaje.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Vfx {
    pub appear: Effect,
    pub vanish: Effect,
}

/// Carácter del sonido: se aplica a todas las melodías del avatar.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Sound {
    /// Multiplicador de frecuencia, de 0.5 a 2.0.
    pub pitch: f32,
    /// Forma de onda: `sine`, `triangle`, `square` o `sawtooth`; vacío conserva la original.
    #[serde(default)]
    pub wave: String,
}

/// Colores de la app. Los siete últimos son opcionales: si faltan, se derivan.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Palette {
    pub base: String,
    pub surface: String,
    pub line: String,
    pub ink: String,
    pub muted: String,
    pub accent: String,
    pub accent_ink: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised_hover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// Elipse de la silueta del personaje, en el espacio 200 × 200 del dibujo.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub(crate) struct Ellipse {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Contenido de `theme.json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Manifest {
    /// Nombre por idioma (`es`, `en`); al menos uno.
    pub name: BTreeMap<String, String>,
    /// Saludo opcional por idioma.
    #[serde(default)]
    pub greeting: BTreeMap<String, String>,
    pub palette: Palette,
    pub vfx: Vfx,
    pub sound: Sound,
    /// Zona clicable del personaje; vacía usa la del robot integrado.
    #[serde(default)]
    pub silhouette: Vec<Ellipse>,
}

/// Un tema ya validado.
#[derive(Debug, Clone)]
pub(crate) struct Theme {
    pub id: String,
    pub builtin: bool,
    pub manifest: Manifest,
    /// `None` para el personaje integrado, que dibuja el frontend.
    pub svg: Option<String>,
}

/// Motivo por el que una carpeta no es un tema usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Warning {
    pub id: String,
    pub reason: String,
}

fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    id.chars().count() <= MAX_ID_CHARS
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_color(color: &str) -> bool {
    let hex = color.strip_prefix('#').unwrap_or("");
    matches!(hex.len(), 3 | 6) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

fn check_colors(palette: &Palette) -> Result<(), String> {
    let required = [
        &palette.base,
        &palette.surface,
        &palette.line,
        &palette.ink,
        &palette.muted,
        &palette.accent,
        &palette.accent_ink,
    ];
    let optional = [
        &palette.bar,
        &palette.hover,
        &palette.active,
        &palette.raised,
        &palette.raised_hover,
        &palette.outline,
        &palette.field,
    ];
    let bad = required
        .into_iter()
        .map(String::as_str)
        .chain(optional.into_iter().flatten().map(String::as_str))
        .find(|c| !valid_color(c));
    bad.map_or(Ok(()), |c| Err(format!("color inválido: {c:?}")))
}

/// Valida un manifiesto ya leído. El llamador conserva solo lo que pasa.
fn validate_manifest(manifest: &Manifest) -> Result<(), String> {
    if manifest.name.is_empty()
        || manifest.name.values().any(|n| {
            n.trim().is_empty()
                || n.chars().count() > MAX_NAME_CHARS
                || n.chars().any(char::is_control)
        })
    {
        return Err("nombre ausente o inválido".into());
    }
    if manifest
        .greeting
        .values()
        .any(|g| g.chars().count() > 200 || g.chars().any(char::is_control))
    {
        return Err("saludo inválido".into());
    }
    check_colors(&manifest.palette)?;
    for effect in [&manifest.vfx.appear, &manifest.vfx.vanish] {
        if !valid_color(&effect.color) {
            return Err(format!("color de efecto inválido: {:?}", effect.color));
        }
        if effect.particles > MAX_PARTICLES {
            return Err("demasiadas partículas".into());
        }
        if !(150..=2000).contains(&effect.duration_ms) {
            return Err("duración del efecto fuera de 150–2000 ms".into());
        }
    }
    if !(0.5..=2.0).contains(&manifest.sound.pitch) {
        return Err("pitch fuera de 0.5–2.0".into());
    }
    if !matches!(
        manifest.sound.wave.as_str(),
        "" | "sine" | "triangle" | "square" | "sawtooth"
    ) {
        return Err("forma de onda desconocida".into());
    }
    if manifest.silhouette.len() > MAX_SILHOUETTE
        || manifest.silhouette.iter().any(|e| {
            ![e.x, e.y, e.width, e.height].iter().all(|v| v.is_finite())
                || e.width <= 0.0
                || e.height <= 0.0
        })
    {
        return Err("silueta inválida".into());
    }
    Ok(())
}

/// Valida un `character.svg`: rechaza (no reescribe) todo lo que pueda ejecutar
/// código o cargar recursos externos.
///
/// Debe tener raíz `<svg` con `viewBox` y un elemento de clase `body-rig`, que es
/// el ancla de las animaciones. La comparación es insensible a mayúsculas.
///
/// Solo admite elementos de dibujo ([`ALLOWED_ELEMENTS`]) y de otros espacios de
/// nombres (`sodipodi:…`): un `<style>` aplicaría a toda la ventana y una
/// etiqueta HTML saldría del `<svg>` al montarse.
pub(crate) fn validate_svg(svg: &str) -> Result<(), String> {
    let lower = svg.to_ascii_lowercase();
    if !lower.trim_start().starts_with("<svg") && !lower.trim_start().starts_with("<?xml") {
        return Err("el archivo no es un SVG".into());
    }
    if !lower.contains("viewbox") {
        return Err("falta viewBox".into());
    }
    if !lower.contains("body-rig") {
        return Err("falta un elemento con la clase body-rig".into());
    }
    for banned in [
        "<script",
        "<foreignobject",
        "<iframe",
        "<object",
        "<embed",
        "<image",
        "<audio",
        "<video",
        "<animate",
        "<set ",
        "<!entity",
        "<!doctype",
        "javascript:",
        "data:",
        "@import",
        "expression(",
    ] {
        if lower.contains(banned) {
            return Err(format!("contenido no permitido: {banned}"));
        }
    }
    if let Some(name) = forbidden_element(&lower) {
        return Err(format!("elemento no permitido: <{name}>"));
    }
    if has_event_handler(&lower) {
        return Err("atributo de evento (on*) no permitido".into());
    }
    if let Some(bad) = external_reference(&lower) {
        return Err(format!("referencia externa no permitida: {bad}"));
    }
    Ok(())
}

/// Elementos de dibujo sin prefijo admitidos, además de los filtros `fe*`.
const ALLOWED_ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textpath",
    "title",
    "desc",
    "metadata",
    "lineargradient",
    "radialgradient",
    "stop",
    "pattern",
    "clippath",
    "mask",
    "marker",
    "filter",
];

/// Primer elemento no admitido, mirando aperturas y cierres (`</p>` también saca
/// al analizador de HTML fuera del SVG). No salta comentarios a propósito: su fin
/// no se interpreta igual en XML y en HTML.
fn forbidden_element(lower: &str) -> Option<&str> {
    lower.split('<').skip(1).find_map(|rest| {
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let name = rest
            .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
            .next()?;
        let allowed = match name.rsplit_once(':') {
            Some((_, local)) => local != "style",
            None => ALLOWED_ELEMENTS.contains(&name) || name.starts_with("fe"),
        };
        (!allowed).then_some(name)
    })
}

/// `true` si algún atributo empieza con `on` (`onload=`, `onclick =`…).
fn has_event_handler(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        let boundary = i == 0
            || matches!(
                bytes[i - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b'/'
            );
        if boundary
            && bytes[i] == b'o'
            && bytes[i + 1] == b'n'
            && bytes[i + 2].is_ascii_alphabetic()
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') && lower[..i].rfind('<') > lower[..i].rfind('>') {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Primer `href`/`xlink:href`/`url(...)` que no apunte a un id interno (`#…`).
fn external_reference(lower: &str) -> Option<String> {
    for key in ["href=", "href =", "url("] {
        let mut rest = lower;
        while let Some(at) = rest.find(key) {
            let after = rest[at + key.len()..].trim_start();
            let value = after.trim_start_matches(['"', '\'', ' ']);
            if !value.starts_with('#') {
                return Some(value.chars().take(24).collect());
            }
            rest = &rest[at + key.len()..];
        }
    }
    None
}

fn read_limited(path: &Path, limit: u64) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!("{}: tamaño o tipo no permitido", path.display()));
    }
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn load_dir(id: &str, dir: &Path) -> Result<Theme, String> {
    if !valid_id(id) {
        return Err("identificador de carpeta inválido".into());
    }
    let manifest: Manifest =
        serde_json::from_str(&read_limited(&dir.join(MANIFEST_FILE), MAX_MANIFEST_BYTES)?)
            .map_err(|e| format!("theme.json: {e}"))?;
    validate_manifest(&manifest)?;
    let svg = read_limited(&dir.join(CHARACTER_FILE), MAX_SVG_BYTES)?;
    validate_svg(&svg)?;
    Ok(Theme {
        id: id.to_owned(),
        builtin: false,
        manifest,
        svg: Some(svg),
    })
}

/// Temas integrados. Si alguno estuviera mal formado es un error de compilación
/// de datos y se informa como aviso en lugar de omitirse en silencio.
pub(crate) fn builtin_themes() -> (Vec<Theme>, Vec<Warning>) {
    let mut themes = Vec::new();
    let mut warnings = Vec::new();
    for (id, json, svg) in BUILTIN {
        let parsed = serde_json::from_str::<Manifest>(json)
            .map_err(|e| e.to_string())
            .and_then(|m| validate_manifest(&m).map(|()| m))
            .and_then(|m| match svg {
                Some(svg) => validate_svg(svg).map(|()| (m, Some((*svg).to_owned()))),
                None => Ok((m, None)),
            });
        match parsed {
            Ok((manifest, svg)) => themes.push(Theme {
                id: (*id).to_owned(),
                builtin: true,
                manifest,
                svg,
            }),
            Err(reason) => warnings.push(Warning {
                id: (*id).to_owned(),
                reason,
            }),
        }
    }
    (themes, warnings)
}

/// Lee los temas de la persona de `<datos>\themes\`. Cada subcarpeta válida es un
/// tema; las demás generan un aviso. Un id que choque con uno integrado se omite.
pub(crate) fn user_themes(data: &Path, taken: &[String]) -> (Vec<Theme>, Vec<Warning>) {
    let mut themes = Vec::new();
    let mut warnings = Vec::new();
    let Ok(entries) = fs::read_dir(data.join(THEMES_DIR)) else {
        return (themes, warnings);
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    dirs.sort();
    for (id, path) in dirs {
        if themes.len() >= MAX_USER_THEMES {
            warnings.push(Warning {
                id,
                reason: "demasiados temas".into(),
            });
            continue;
        }
        if taken.contains(&id) {
            warnings.push(Warning {
                id,
                reason: "el id pertenece a un tema integrado".into(),
            });
            continue;
        }
        match load_dir(&id, &path) {
            Ok(theme) => themes.push(theme),
            Err(reason) => warnings.push(Warning { id, reason }),
        }
    }
    (themes, warnings)
}

/// Integrados primero, luego los de la persona; con los avisos de ambos.
pub(crate) fn all_themes(data: &Path) -> (Vec<Theme>, Vec<Warning>) {
    let (mut themes, mut warnings) = builtin_themes();
    let taken: Vec<String> = BUILTIN.iter().map(|(id, ..)| (*id).to_owned()).collect();
    let (user, more) = user_themes(data, &taken);
    themes.extend(user);
    warnings.extend(more);
    (themes, warnings)
}

/// Id del tema por defecto guardado, si lo hay y es sintácticamente válido.
pub(crate) fn read_default(data: &Path) -> Option<String> {
    let id = fs::read_to_string(data.join(DEFAULT_FILE)).ok()?;
    let id = id.trim();
    valid_id(id).then(|| id.to_owned())
}

/// Elige el tema por defecto; si el guardado ya no existe, el integrado.
pub(crate) fn default_theme<'a>(themes: &'a [Theme], saved: Option<&str>) -> Option<&'a Theme> {
    saved
        .and_then(|id| themes.iter().find(|t| t.id == id))
        .or_else(|| themes.iter().find(|t| t.id == FALLBACK_ID))
        .or_else(|| themes.first())
}

/// Guarda el tema por defecto. Falla si el id no corresponde a un tema válido.
pub(crate) fn write_default(data: &Path, id: &str) -> Result<(), String> {
    let (themes, _) = all_themes(data);
    if !themes.iter().any(|t| t.id == id) {
        return Err("tema inexistente".into());
    }
    fs::create_dir_all(data).map_err(|e| e.to_string())?;
    fs::write(data.join(DEFAULT_FILE), id).map_err(|e| e.to_string())
}

/// Borra el tema de la persona `id`. Los integrados no se pueden borrar. Si era el
/// tema por defecto, la selección vuelve al integrado.
pub(crate) fn delete_user_theme(data: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) || BUILTIN.iter().any(|(b, ..)| *b == id) {
        return Err("no se puede borrar".into());
    }
    let root = data.join(THEMES_DIR);
    let dir = root.join(id);
    // Debe ser una carpeta real hija directa de `themes`, no un enlace.
    let meta = fs::symlink_metadata(&dir).map_err(|_| "tema inexistente".to_owned())?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("no se puede borrar".into());
    }
    fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    if read_default(data).as_deref() == Some(id) {
        let _ = fs::remove_file(data.join(DEFAULT_FILE));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r##"{
      "name": {"es": "Prueba", "en": "Test"},
      "palette": {"base":"#111","surface":"#222222","line":"#333","ink":"#eee","muted":"#aaa","accent":"#f80","accent_ink":"#000"},
      "vfx": {"appear":{"kind":"burst","color":"#fa0","particles":12,"duration_ms":800},
              "vanish":{"kind":"fade","color":"#fa0","particles":0,"duration_ms":600}},
      "sound": {"pitch": 1.2, "wave": "triangle"}
    }"##;
    const SVG: &str = r##"<svg viewBox="0 0 200 200"><g class="body-rig"><circle cx="100" cy="100" r="40" fill="url(#g)"/></g></svg>"##;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("boetos-themes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(data: &Path, id: &str, manifest: &str, svg: &str) {
        let dir = data.join(THEMES_DIR).join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest).unwrap();
        fs::write(dir.join(CHARACTER_FILE), svg).unwrap();
    }

    #[test]
    fn the_builtin_theme_is_valid_and_is_the_fallback() {
        let (themes, warnings) = builtin_themes();
        assert!(warnings.is_empty(), "{warnings:?}");
        let robot = default_theme(&themes, None).unwrap();
        assert_eq!(robot.id, FALLBACK_ID);
        assert!(robot.builtin && robot.svg.is_none());
    }

    #[test]
    fn a_valid_user_theme_is_listed_after_the_builtin() {
        let data = scratch("valid");
        put(&data, "naranja", MANIFEST, SVG);
        let (themes, warnings) = all_themes(&data);
        assert!(warnings.is_empty(), "{warnings:?}");
        let last = themes.last().unwrap();
        assert_eq!(last.id, "naranja");
        assert!(!last.builtin && last.svg.is_some());
        assert_eq!(themes.len(), BUILTIN.len() + 1);
        assert!(themes[..BUILTIN.len()].iter().all(|t| t.builtin));
    }

    #[test]
    fn a_broken_theme_is_skipped_with_a_warning_and_the_rest_still_load() {
        let data = scratch("broken");
        put(&data, "bueno", MANIFEST, SVG);
        put(&data, "roto", "{no es json", SVG);
        put(&data, "color", &MANIFEST.replace("#f80", "rojo"), SVG);
        put(&data, "Mayus", MANIFEST, SVG);
        let (themes, warnings) = all_themes(&data);
        assert_eq!(themes.len(), BUILTIN.len() + 1);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn a_user_theme_cannot_shadow_a_builtin() {
        let data = scratch("shadow");
        put(&data, FALLBACK_ID, MANIFEST, SVG);
        let (themes, warnings) = all_themes(&data);
        assert_eq!(themes.len(), BUILTIN.len());
        assert!(themes[0].builtin);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn dangerous_svg_is_rejected() {
        assert!(validate_svg(SVG).is_ok());
        for bad in [
            r#"<svg viewBox="0 0 1 1"><g class="body-rig"/><script>alert(1)</script></svg>"#,
            r#"<svg viewBox="0 0 1 1" onload="x()"><g class="body-rig"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig" OnClick = "x()"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig"/><foreignObject/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig"/><use href="http://x/y.svg#a"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig"/><use xlink:href="file.svg#a"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig" fill="url(https://x/a)"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g class="body-rig"/><image href="data:image/png;base64,AA"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><style>@import 'x.css';</style><g class="body-rig"/></svg>"#,
            r#"<svg viewBox="0 0 1 1"><g/></svg>"#,
            r#"<svg><g class="body-rig"/></svg>"#,
            "<html></html>",
        ] {
            assert!(validate_svg(bad).is_err(), "debía rechazarse: {bad}");
        }
    }

    #[test]
    fn style_elements_and_html_are_rejected_with_the_reason() {
        for bad in [
            "<style>.pcard .warn{display:none}</style>",
            "<STYLE>g{}</STYLE>",
            "<svg:style>g{}</svg:style>",
            "<div style=\"position:fixed\">x</div>",
            "<img src=x>",
            "</p>",
            "<!--> <b>x</b> -->",
        ] {
            let svg = SVG.replace("</svg>", &format!("{bad}</svg>"));
            let reason = validate_svg(&svg).unwrap_err();
            assert!(reason.contains("elemento no permitido"), "{bad}: {reason}");
        }
        let drawing = SVG.replace(
            "</svg>",
            "<!-- nota --><sodipodi:namedview/><filter><feGaussianBlur/></filter></svg>",
        );
        assert_eq!(validate_svg(&drawing), Ok(()));
    }

    #[test]
    fn manifest_limits_are_enforced() {
        let ok: Manifest = serde_json::from_str(MANIFEST).unwrap();
        assert!(validate_manifest(&ok).is_ok());
        let mut m = ok.clone();
        m.vfx.appear.particles = 99;
        assert!(validate_manifest(&m).is_err());
        let mut m = ok.clone();
        m.vfx.vanish.duration_ms = 5;
        assert!(validate_manifest(&m).is_err());
        let mut m = ok.clone();
        m.sound.pitch = 9.0;
        assert!(validate_manifest(&m).is_err());
        let mut m = ok.clone();
        m.sound.wave = "noise".into();
        assert!(validate_manifest(&m).is_err());
        let mut m = ok;
        m.name.clear();
        assert!(validate_manifest(&m).is_err());
    }

    #[test]
    fn the_default_falls_back_to_the_builtin_when_it_disappears() {
        let data = scratch("default");
        put(&data, "naranja", MANIFEST, SVG);
        write_default(&data, "naranja").unwrap();
        let (themes, _) = all_themes(&data);
        assert_eq!(
            default_theme(&themes, read_default(&data).as_deref())
                .unwrap()
                .id,
            "naranja"
        );
        delete_user_theme(&data, "naranja").unwrap();
        let (themes, _) = all_themes(&data);
        assert_eq!(
            default_theme(&themes, read_default(&data).as_deref())
                .unwrap()
                .id,
            FALLBACK_ID
        );
        assert!(read_default(&data).is_none());
        assert!(write_default(&data, "naranja").is_err());
    }

    #[test]
    fn builtin_and_invalid_ids_cannot_be_deleted() {
        let data = scratch("delete");
        assert!(delete_user_theme(&data, FALLBACK_ID).is_err());
        assert!(delete_user_theme(&data, "../x").is_err());
        assert!(delete_user_theme(&data, "no-existe").is_err());
    }

    // ---- Contrato de calidad de los personajes integrados ----

    fn channel(c: u8) -> f64 {
        let c = f64::from(c) / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    /// Luminancia relativa WCAG de `#rgb` o `#rrggbb`.
    fn luminance(hex: &str) -> f64 {
        let h = hex.trim_start_matches('#');
        let full: String = if h.len() == 3 {
            h.chars().flat_map(|c| [c, c]).collect()
        } else {
            h.to_owned()
        };
        let v = |i: usize| channel(u8::from_str_radix(&full[i..i + 2], 16).unwrap());
        0.2126 * v(0) + 0.7152 * v(2) + 0.0722 * v(4)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn every_builtin_palette_is_legible() {
        let (themes, warnings) = builtin_themes();
        assert!(warnings.is_empty(), "{warnings:?}");
        for theme in &themes {
            let p = &theme.manifest.palette;
            for (fg, bg, min, what) in [
                (&p.ink, &p.base, 7.0, "texto sobre el fondo"),
                (&p.ink, &p.surface, 7.0, "texto sobre las tarjetas"),
                (
                    &p.muted,
                    &p.surface,
                    4.5,
                    "texto atenuado sobre las tarjetas",
                ),
                (&p.accent_ink, &p.accent, 4.5, "texto sobre el acento"),
                (&p.accent, &p.base, 4.5, "acento sobre el fondo"),
            ] {
                let ratio = contrast(fg, bg);
                assert!(ratio >= min, "{}: {what} {ratio:.2} < {min}", theme.id);
            }
        }
    }

    #[test]
    fn every_builtin_character_meets_the_drawing_contract() {
        let (themes, _) = builtin_themes();
        let mut ids = std::collections::BTreeSet::new();
        for theme in themes.iter().filter(|t| t.svg.is_some()) {
            let svg = theme.svg.as_deref().unwrap();
            for class in [
                "body-rig",
                "head",
                "left-arm",
                "right-arm",
                "eyes",
                "typing",
                "gear",
                "stars",
                "sleep",
                "waves",
                "clock",
                "dust",
            ] {
                assert!(svg.contains(class), "{}: falta la clase {class}", theme.id);
            }
            for eyes in ["neutral", "happy", "sad", "wide", "focus", "sleep"] {
                assert!(
                    svg.split("data-eyes=\"").skip(1).any(|r| r
                        .split('"')
                        .next()
                        .unwrap()
                        .split_whitespace()
                        .any(|w| w == eyes)),
                    "{}: falta la expresión {eyes}",
                    theme.id
                );
            }
            for pose in [
                "thinking",
                "success",
                "standby",
                "tooling",
                "listening",
                "stopping",
                "landing",
                "error",
                "warning",
                "success_soft",
            ] {
                assert!(
                    svg.split("data-pose=\"").skip(1).any(|r| r
                        .split('"')
                        .next()
                        .unwrap()
                        .split_whitespace()
                        .any(|w| w == pose)),
                    "{}: falta el accesorio de la pose {pose}",
                    theme.id
                );
            }
            // Los ids de degradado no pueden repetirse entre personajes: comparten documento.
            for id in svg
                .split(" id=\"")
                .skip(1)
                .map(|r| r.split('"').next().unwrap().to_owned())
            {
                assert!(ids.insert(id.clone()), "{}: id repetido {id}", theme.id);
            }
            let m = &theme.manifest;
            assert!(!m.silhouette.is_empty(), "{}: falta la silueta", theme.id);
            for e in &m.silhouette {
                assert!(
                    e.x >= 0.0 && e.y >= 0.0 && e.x + e.width <= 200.0 && e.y + e.height <= 200.0,
                    "{}: silueta fuera del dibujo",
                    theme.id
                );
            }
            assert!(
                m.greeting.contains_key("es") && m.greeting.contains_key("en"),
                "{}: falta el saludo",
                theme.id
            );
        }
    }
}

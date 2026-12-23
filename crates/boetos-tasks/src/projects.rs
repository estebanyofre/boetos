//! Proyectos: carpetas de trabajo registradas por la persona, que Boetos solo mira.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Carpeta de trabajo registrada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: u64,
}

/// Valida un nombre de proyecto (no vacío, hasta 60 caracteres, sin control).
pub fn is_project_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= 60 && !name.chars().any(char::is_control)
}

/// Normaliza la ruta de un proyecto: absoluta, sin NUL y existente como
/// carpeta. Devuelve la ruta canónica o `None`.
pub fn project_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\0') || !Path::new(raw).is_absolute() {
        return None;
    }
    let canonical = std::fs::canonicalize(raw).ok()?;
    canonical.is_dir().then_some(canonical)
}

/// Quita el prefijo `\\?\` que Windows agrega a las rutas canónicas.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_paths_must_be_existing_absolute_folders() {
        let dir = std::env::temp_dir();
        assert!(project_path(&dir.to_string_lossy()).is_some());
        assert!(project_path("relativa/carpeta").is_none());
        assert!(project_path("").is_none());
        let file = dir.join(format!("boetos-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&file, "x").unwrap();
        assert!(
            project_path(&file.to_string_lossy()).is_none(),
            "un archivo no es proyecto"
        );
        std::fs::remove_file(file).unwrap();
        assert!(project_path(&dir.join("no-existe-boetos").to_string_lossy()).is_none());
    }

    #[test]
    fn project_names_are_checked() {
        assert!(is_project_name(" Mi app "));
        assert!(!is_project_name("  "));
        assert!(!is_project_name(&"x".repeat(61)));
    }
}

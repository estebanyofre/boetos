//! Directorio de datos de la app (base de tareas, ajustes, catálogo de modelos,
//! posiciones del avatar).
//!
//! Por defecto es el directorio de datos locales del sistema. Para pruebas
//! nativas que no deben tocar los datos reales de esta máquina,
//! `BOETOS_DATA_DIR` (definida y no vacía) redirige todo a esa ruta, que se
//! crea si hace falta. Las credenciales no cambian: siguen en el almacén del
//! sistema operativo.

use std::{env, path::PathBuf};

use tauri::Manager;

pub(crate) const ENV_VAR: &str = "BOETOS_DATA_DIR";

/// El override sólo aplica si la variable está definida y no vacía.
fn override_dir(raw: Option<&str>) -> Option<PathBuf> {
    raw.map(str::trim)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// Directorio donde el host guarda sus datos. Funciona con el `AppHandle` del
/// arranque y con la ventana del avatar (posiciones).
pub(crate) fn resolve<R: tauri::Runtime>(
    manager: &impl Manager<R>,
) -> Result<PathBuf, tauri::Error> {
    let raw = env::var(ENV_VAR).ok();
    if let Some(dir) = override_dir(raw.as_deref()) {
        std::fs::create_dir_all(&dir)?;
        return Ok(dir);
    }
    manager.path().app_local_data_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_non_empty_value_overrides() {
        assert_eq!(override_dir(None), None);
        assert_eq!(override_dir(Some("")), None);
        assert_eq!(override_dir(Some("   ")), None);
        assert_eq!(
            override_dir(Some("C:/datos-de-prueba")),
            Some(PathBuf::from("C:/datos-de-prueba"))
        );
        assert_eq!(
            override_dir(Some("  relativo/prueba  ")),
            Some(PathBuf::from("relativo/prueba"))
        );
        // La variable de entorno real no se fija aquí: `env::set_var` es
        // `unsafe` en Rust 2024 y las pruebas de este paquete corren en
        // paralelo dentro de un mismo proceso, así que no hay forma aislada de
        // fijarla sin afectar a las demás. La resolución completa se verifica
        // con la prueba nativa de punta a punta, que corre en su propio proceso
        // con `BOETOS_DATA_DIR` apuntando a un directorio temporal.
    }
}

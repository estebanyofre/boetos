//! Búsqueda de ejecutables en el `PATH`.

use std::path::PathBuf;

/// Busca `name` en el `PATH` (en Windows prueba `.exe`, `.cmd` y `.bat`).
///
/// Sirve para resolver el comando de un servidor MCP a una ruta absoluta antes de
/// guardarlo. No ejecuta nada; devuelve `None` si no lo encuentra.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::split_paths(&paths)
        .flat_map(|dir| suffixes.iter().map(move |s| dir.join(format!("{name}{s}"))))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_program_ignores_unknown_names() {
        assert!(find_program("boetos-no-existe-xyz").is_none());
    }
}

//! Qué carpetas de la persona se le pueden abrir a un servidor aislado.
use std::path::{Component, Path, PathBuf};

/// Por qué una carpeta no se puede permitir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FolderError {
    /// No existe, no es una carpeta o no se puede consultar.
    #[error("la carpeta no existe o no se puede abrir")]
    Missing,
    /// Raíz de un disco, unidad de red, carpeta de la persona, del sistema o de Boetos.
    #[error("esa carpeta es demasiado amplia o está reservada; elegí una más específica")]
    Protected,
}

/// Forma canónica sin el prefijo `\\?\` de Windows. Conserva una ruta de red tal cual (`\\?\UNC\`),
/// que [`allowed_folder`] rechaza.
pub(super) fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let full = path.canonicalize()?;
    let text = full.to_string_lossy();
    Ok(match text.strip_prefix(r"\\?\") {
        Some(short) if short.as_bytes().get(1) == Some(&b':') => PathBuf::from(short),
        _ => full,
    })
}

/// Carpetas de estas variables de entorno, en forma canónica.
fn roots<'a>(names: &'a [&str]) -> impl Iterator<Item = PathBuf> + 'a {
    names
        .iter()
        .filter_map(std::env::var_os)
        .filter_map(|path| canonical(Path::new(&path)).ok())
}

/// Carpetas del sistema: un contenedor ya puede leer lo que necesita de ellas.
pub(super) fn is_system(path: &Path) -> bool {
    roots(&["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"]).any(|root| path.starts_with(root))
}

/// Comprueba `path` y devuelve la ruta real que hay que guardar (sin enlaces ni `..`).
///
/// `data` es la carpeta de datos de Boetos: ni ella ni nada que la contenga o que esté adentro
/// se puede abrir, porque guarda los datos de los otros servidores y el historial.
///
/// # Errors
/// [`FolderError::Missing`] si no es una carpeta existente y [`FolderError::Protected`] si darla
/// equivaldría a quitar el aislamiento.
pub fn allowed_folder(path: &Path, data: &Path) -> Result<PathBuf, FolderError> {
    let folder = canonical(path).map_err(|_| FolderError::Missing)?;
    if !path.is_absolute() || !folder.is_dir() {
        return Err(FolderError::Missing);
    }
    let data = canonical(data).map_err(|_| FolderError::Missing)?;
    let network = folder.to_string_lossy().starts_with(r"\\");
    let root = !folder
        .components()
        .any(|part| matches!(part, Component::Normal(_)));
    let holds_reserved = roots(&[
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
    ])
    .chain([data.clone()])
    .any(|reserved| reserved.starts_with(&folder));
    if network || root || holds_reserved || is_system(&folder) || folder.starts_with(data) {
        return Err(FolderError::Protected);
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_specific_folders_of_the_person_can_be_opened() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("datos");
        let notes = dir.path().join("notas");
        for path in [&data.join("mcp"), &notes] {
            std::fs::create_dir_all(path).unwrap();
        }
        let check = |path: &Path| allowed_folder(path, &data);

        assert_eq!(check(&notes), Ok(canonical(&notes).unwrap()));
        assert_eq!(
            check(&data.join("..").join("notas")),
            Ok(canonical(&notes).unwrap()),
            "se guarda la ruta real"
        );
        for reserved in [&data, &data.join("mcp"), dir.path()] {
            assert_eq!(check(reserved), Err(FolderError::Protected), "{reserved:?}");
        }
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        let home = canonical(Path::new(&home)).unwrap();
        for wide in home.ancestors() {
            assert_eq!(check(wide), Err(FolderError::Protected), "{wide:?}");
        }
        assert_eq!(
            check(&dir.path().join("no-existe")),
            Err(FolderError::Missing)
        );
        let file = notes.join("a.txt");
        std::fs::write(&file, "a").unwrap();
        assert_eq!(check(&file), Err(FolderError::Missing));
        #[cfg(windows)]
        for system in ["SystemRoot", "ProgramFiles"] {
            let path = PathBuf::from(std::env::var_os(system).unwrap());
            assert_eq!(check(&path), Err(FolderError::Protected));
        }
    }
}

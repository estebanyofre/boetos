//! Observación de solo lectura de la carpeta de un proyecto.
//!
//! Nada de esto modifica archivos ni lanza programas arbitrarios: recorre la
//! carpeta registrada y ejecuta `git status` con argumentos fijos.

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{process::Command, time::timeout};

/// Carpetas que no se recorren (dependencias y artefactos).
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "__pycache__",
    ".next",
];
/// Entradas que se visitan como máximo, para acotar el costo.
const MAX_VISITED: usize = 20_000;
/// Plazo de las consultas externas.
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);

/// Archivos modificados en los últimos `within_secs` segundos, del más
/// reciente al más antiguo, con su ruta relativa (con `/`) y mtime Unix.
///
/// Se ignoran las carpetas de dependencias y se visitan hasta
/// [`MAX_VISITED`] entradas; los enlaces simbólicos no se siguen.
pub fn recent_files(root: &Path, within_secs: u64, limit: usize) -> Vec<(String, u64)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let since = now.saturating_sub(within_secs);
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_VISITED {
                found.sort_by_key(|a: &(String, u64)| std::cmp::Reverse(a.1));
                found.truncate(limit);
                return found;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let name = entry.file_name();
                if !SKIP_DIRS.iter().any(|skip| name == *skip) {
                    stack.push(path);
                }
            } else if kind.is_file()
                && let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
                && let Ok(since_epoch) = modified.duration_since(UNIX_EPOCH)
                && since_epoch.as_secs() >= since
                && let Ok(relative) = path.strip_prefix(root)
            {
                found.push((
                    relative.to_string_lossy().replace('\\', "/"),
                    since_epoch.as_secs(),
                ));
            }
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.1));
    found.truncate(limit);
    found
}

/// Resumen de `git status` de la carpeta (`None` si no es un repositorio, git
/// no está instalado o tardó demasiado). Hasta `max_lines` líneas.
pub async fn git_status(root: &Path, max_lines: usize) -> Option<String> {
    let mut command = Command::new("git");
    command
        .args(["status", "--porcelain=v1", "--branch"])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = timeout(QUERY_TIMEOUT, command.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = text.lines().collect();
    let extra = lines.len().saturating_sub(max_lines);
    lines.truncate(max_lines);
    let mut summary = lines.join("\n");
    if extra > 0 {
        summary.push_str(&format!("\n… y {extra} más"));
    }
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_skip_dependencies_and_old_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/x")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main(){}").unwrap();
        std::fs::write(dir.path().join("node_modules/x/i.js"), "x").unwrap();
        let hits = recent_files(dir.path(), 60, 10);
        let names: Vec<_> = hits.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["src/main.rs"]);
        assert!(recent_files(dir.path(), 0, 10).len() <= 1);
        assert!(recent_files(&dir.path().join("nada"), 60, 10).is_empty());
    }

    #[tokio::test]
    async fn a_missing_folder_has_no_git_status() {
        assert!(
            git_status(&std::env::temp_dir().join("boetos-no-existe-xyz"), 5)
                .await
                .is_none()
        );
    }
}

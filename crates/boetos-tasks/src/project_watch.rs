//! Observación de solo lectura de la carpeta de un proyecto y de los
//! procesos de las herramientas externas.
//!
//! Nada de esto modifica archivos ni lanza programas arbitrarios: recorre la
//! carpeta registrada, ejecuta `git status` con argumentos fijos y consulta la
//! lista de procesos del sistema.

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

/// Procesos cuyo nombre empieza con alguno de `names` (sin `.exe`): `(nombre, pid)`.
pub async fn running_tools(names: &[&str]) -> Vec<(String, u32)> {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("tasklist");
        c.args(["/FO", "CSV", "/NH"]);
        c
    } else {
        let mut c = Command::new("ps");
        c.args(["-A", "-o", "pid=,comm="]);
        c
    };
    command
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let Ok(Ok(output)) = timeout(QUERY_TIMEOUT, command.output()).await else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let rows = if cfg!(windows) {
        parse_tasklist(&text)
    } else {
        parse_ps(&text)
    };
    rows.into_iter()
        .filter(|(name, _)| {
            let lower = name.to_lowercase();
            names.iter().any(|n| lower.starts_with(n))
        })
        .collect()
}

/// `"claude.exe","1234","Console",…` → `("claude", 1234)`.
fn parse_tasklist(text: &str) -> Vec<(String, u32)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.trim().trim_matches('"').split("\",\"");
            let name = fields.next()?;
            let pid = fields.next()?.parse().ok()?;
            Some((name.trim_end_matches(".exe").to_owned(), pid))
        })
        .collect()
}

/// `  1234 claude` → `("claude", 1234)`.
fn parse_ps(text: &str) -> Vec<(String, u32)> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let name = parts.next()?;
            Some((name.rsplit('/').next()?.to_owned(), pid))
        })
        .collect()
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

    #[test]
    fn process_lists_are_parsed_on_both_platforms() {
        let win = "\"claude.exe\",\"1234\",\"Console\",\"1\",\"50,000 K\"\n\"node.exe\",\"9\",\"Console\",\"1\",\"1 K\"\n";
        assert_eq!(parse_tasklist(win)[0], ("claude".to_owned(), 1234));
        let unix = "  1234 claude\n   77 /usr/bin/node\n";
        assert_eq!(
            parse_ps(unix),
            [("claude".to_owned(), 1234), ("node".to_owned(), 77)]
        );
    }

    #[tokio::test]
    async fn querying_processes_never_panics() {
        let _ = running_tools(&["codex", "claude", "opencode"]).await;
        assert!(
            git_status(&std::env::temp_dir().join("boetos-no-existe-xyz"), 5)
                .await
                .is_none()
        );
    }
}

//! Lo que el agente hace dentro de la carpeta de un proyecto vinculado a un chat: mirar,
//! leer, escribir y ejecutar ([ADR-0019](../../../Docs/adr/0019-chats-de-proyecto.md)).
//!
//! Las rutas de archivos quedan confinadas a la carpeta. Los comandos **no**: arrancan ahí,
//! pero pueden hacer todo lo que puede la persona; los frena el nivel de aprobación del chat.
//!
//! Todas las funciones devuelven texto para el modelo; el `Err` es el motivo por el que no se
//! pudo, también redactado para él.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::io::{AsyncRead, AsyncReadExt};

/// Tope de lo que devuelve una lectura o una salida de comando, en caracteres.
const MAX_OUTPUT_CHARS: usize = 11_000;
const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 512 * 1024;
const MAX_ENTRIES: usize = 300;
const MAX_MATCHES: usize = 80;
const MAX_SEARCHED_FILES: usize = 5_000;
const MAX_SEARCHED_BYTES: u64 = 512 * 1024;
const MAX_INSTRUCTIONS_CHARS: usize = 24_000;
/// Carpetas generadas o ajenas que una búsqueda no recorre.
const SKIPPED: [&str; 8] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "Library",
    "__pycache__",
];
/// Archivo de instrucciones del proyecto, por orden de preferencia.
const INSTRUCTIONS: [&str; 4] = ["AGENTS.md", "agents.md", "AGENT.md", "agent.md"];

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// Ruta real de `relative` dentro de `root`, exista o no.
///
/// Rechaza rutas absolutas, `..` y enlaces que lleven fuera de la carpeta.
fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let outside = || "La ruta tiene que quedar dentro de la carpeta del proyecto.".to_owned();
    let root = root
        .canonicalize()
        .map_err(|_| "La carpeta del proyecto ya no existe.".to_owned())?;
    let mut path = root.clone();
    let mut missing = false;
    for part in Path::new(relative.trim()).components() {
        let name = match part {
            Component::CurDir => continue,
            // `:` abriría un flujo alternativo de NTFS.
            Component::Normal(name) if !name.to_string_lossy().contains(':') => name,
            _ => return Err(outside()),
        };
        path.push(name);
        if missing {
            continue;
        }
        match path.symlink_metadata() {
            Ok(_) => {
                // Un enlace roto no se puede comprobar: se rechaza en vez de escribir a través.
                path = path.canonicalize().map_err(|_| outside())?;
                if !path.starts_with(&root) {
                    return Err(outside());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing = true,
            Err(_) => return Err(outside()),
        }
    }
    Ok(path)
}

fn read_text(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|_| "No existe ese archivo.".to_owned())?;
    if !meta.is_file() {
        return Err("Eso no es un archivo.".into());
    }
    if meta.len() > MAX_READ_BYTES {
        return Err("El archivo es demasiado grande para leerlo.".into());
    }
    let bytes = fs::read(path).map_err(|_| "No se pudo leer el archivo.".to_owned())?;
    String::from_utf8(bytes).map_err(|_| "El archivo no es texto UTF-8.".into())
}

fn clip_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// El `AGENTS.md` (o `agent.md`) de la carpeta, recortado; `None` si no tiene.
pub fn project_instructions(root: &Path) -> Option<(&'static str, String)> {
    INSTRUCTIONS.iter().find_map(|name| {
        let text = read_text(&resolve(root, name).ok()?).ok()?;
        Some((*name, clip_chars(&text, MAX_INSTRUCTIONS_CHARS)))
    })
}

/// Las entradas de una carpeta del proyecto (un solo nivel); las carpetas terminan en `/`.
pub fn list_files(root: &Path, path: &str) -> Result<String, String> {
    let dir = resolve(root, path)?;
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map_err(|_| "No existe esa carpeta.".to_owned())?
        .flatten()
        .map(|entry| {
            let mut name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                name.push('/');
            }
            name
        })
        .collect();
    names.sort_by_key(|name| (!name.ends_with('/'), name.to_lowercase()));
    let more = names.len().saturating_sub(MAX_ENTRIES);
    names.truncate(MAX_ENTRIES);
    if names.is_empty() {
        return Ok("La carpeta está vacía.".into());
    }
    if more > 0 {
        names.push(format!("… y {more} más"));
    }
    Ok(names.join("\n"))
}

/// Líneas que contienen `query` (sin distinguir mayúsculas), como `ruta:línea: texto`.
pub fn search_files(root: &Path, query: &str, path: &str) -> Result<String, String> {
    let needle = query.to_lowercase();
    if needle.trim().is_empty() {
        return Err("Falta qué buscar.".into());
    }
    let start = resolve(root, path)?;
    let root = root
        .canonicalize()
        .map_err(|_| "La carpeta del proyecto ya no existe.".to_owned())?;
    let mut pending = vec![start];
    let mut found = Vec::new();
    let mut files = 0;
    while let Some(current) = pending.pop() {
        if found.len() >= MAX_MATCHES || files >= MAX_SEARCHED_FILES {
            found.push("… hay más: acotá la búsqueda.".into());
            break;
        }
        if current.is_dir() {
            let Ok(entries) = fs::read_dir(&current) else {
                continue;
            };
            let mut children: Vec<PathBuf> = entries
                .flatten()
                // Los enlaces no se siguen: podrían salir de la carpeta o dar vueltas.
                .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_symlink()))
                .filter(|entry| !SKIPPED.iter().any(|skip| entry.file_name() == *skip))
                .map(|entry| entry.path())
                .collect();
            children.sort_by(|a, b| b.cmp(a));
            pending.extend(children);
            continue;
        }
        files += 1;
        if fs::metadata(&current).is_ok_and(|meta| meta.len() > MAX_SEARCHED_BYTES) {
            continue;
        }
        let Ok(text) = read_text(&current) else {
            continue;
        };
        let shown = current.strip_prefix(&root).unwrap_or(&current);
        for (number, line) in text.lines().enumerate() {
            if found.len() >= MAX_MATCHES {
                break;
            }
            if line.to_lowercase().contains(&needle) {
                found.push(format!(
                    "{}:{}: {}",
                    shown.display(),
                    number + 1,
                    clip_chars(line.trim(), 200)
                ));
            }
        }
    }
    if found.is_empty() {
        return Ok("Sin coincidencias.".into());
    }
    Ok(clip_chars(&found.join("\n"), MAX_OUTPUT_CHARS))
}

/// Un archivo de texto desde la línea `from` (la primera es 1), hasta donde entre.
pub fn read_file(root: &Path, path: &str, from: u32) -> Result<String, String> {
    let text = read_text(&resolve(root, path)?)?;
    let from = from.max(1) as usize;
    let total = text.lines().count();
    let mut out = String::new();
    for (number, line) in text.lines().enumerate().skip(from - 1) {
        if out.chars().count() + line.chars().count() > MAX_OUTPUT_CHARS {
            if out.is_empty() {
                out = clip_chars(line, MAX_OUTPUT_CHARS);
            }
            out.push_str(&format!(
                "\n… el archivo tiene {total} líneas: seguí con from_line {}.",
                (number + 1).max(from + 1)
            ));
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    if out.is_empty() {
        return Ok(format!("No hay líneas ahí: el archivo tiene {total}."));
    }
    Ok(out)
}

/// Crea o reemplaza un archivo, con sus carpetas.
pub fn write_file(root: &Path, path: &str, content: &str) -> Result<String, String> {
    if content.len() > MAX_WRITE_BYTES {
        return Err("Es demasiado contenido para un solo archivo.".into());
    }
    let target = resolve(root, path)?;
    let failed = |_| "No se pudo escribir el archivo.".to_owned();
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    fs::write(&target, content).map_err(failed)?;
    Ok(format!("Escrito {path} ({} bytes).", content.len()))
}

/// Reemplaza `old` por `new` en un archivo; `old` tiene que aparecer una sola vez. Respeta
/// los saltos de línea de Windows del archivo.
pub fn edit_file(root: &Path, path: &str, old: &str, new: &str) -> Result<String, String> {
    let target = resolve(root, path)?;
    let text = read_text(&target)?;
    let (old, new) = if text.contains("\r\n") && !old.contains('\r') {
        (old.replace('\n', "\r\n"), new.replace('\n', "\r\n"))
    } else {
        (old.to_owned(), new.to_owned())
    };
    if old.is_empty() {
        return Err("«old» no puede estar vacío.".into());
    }
    match text.matches(&old).count() {
        0 => Err("«old» no está en el archivo: leelo y copiá el texto exacto.".into()),
        1 => {
            fs::write(&target, text.replacen(&old, &new, 1))
                .map_err(|_| "No se pudo escribir el archivo.".to_owned())?;
            Ok(format!("Editado {path}."))
        }
        times => Err(format!(
            "«old» aparece {times} veces: sumale contexto para que sea único."
        )),
    }
}

/// Lo último que escribió un flujo, sin guardar más que eso en memoria.
async fn tail(stream: Option<impl AsyncRead + Unpin>) -> Vec<u8> {
    let mut kept = Vec::new();
    let Some(mut stream) = stream else {
        return kept;
    };
    let mut chunk = [0; 4096];
    while let Ok(read @ 1..) = stream.read(&mut chunk).await {
        kept.extend_from_slice(&chunk[..read]);
        if kept.len() > 2 * MAX_OUTPUT_CHARS {
            kept.drain(..kept.len() - MAX_OUTPUT_CHARS);
        }
    }
    kept
}

#[cfg(windows)]
mod tree {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::System::{JobObjects::*, Threading::CREATE_NO_WINDOW};

    /// El comando y todo lo que arranque; al soltarlo se termina el árbol.
    pub struct Tree(Option<OwnedHandle>);

    pub fn shell(command: &str) -> tokio::process::Command {
        let script = format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8\n{command}\n$ok=$?; if ($LASTEXITCODE) {{ exit $LASTEXITCODE }}; if (-not $ok) {{ exit 1 }}"
        );
        let mut shell = tokio::process::Command::new("powershell.exe");
        shell
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ])
            .creation_flags(CREATE_NO_WINDOW);
        shell
    }

    impl Tree {
        pub fn adopt(child: &tokio::process::Child) -> Self {
            // SAFETY: el job anónimo no se hereda y se posee hasta soltar la guarda; los
            // handles usados siguen abiertos durante cada llamada.
            unsafe {
                let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if raw.is_null() {
                    return Self(None);
                }
                let job = OwnedHandle::from_raw_handle(raw);
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                );
                if let Some(process) = child.raw_handle() {
                    AssignProcessToJobObject(job.as_raw_handle(), process);
                }
                Self(Some(job))
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if let Some(job) = &self.0 {
                // SAFETY: el handle sigue abierto; se cierra después.
                unsafe {
                    TerminateJobObject(job.as_raw_handle(), 1);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod tree {
    /// El grupo de procesos del comando; al soltarlo se lo termina.
    pub struct Tree(Option<u32>);

    pub fn shell(command: &str) -> tokio::process::Command {
        let mut shell = tokio::process::Command::new("/bin/sh");
        shell.args(["-c", command]).process_group(0);
        shell
    }

    impl Tree {
        pub fn adopt(child: &tokio::process::Child) -> Self {
            Self(child.id())
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if let Some(group) = self.0 {
                let _ = std::process::Command::new("/bin/kill")
                    .args(["-KILL", "--", &format!("-{group}")])
                    .status();
            }
        }
    }
}

/// Corre `command` con la carpeta como directorio de trabajo (PowerShell en Windows, `sh`
/// en el resto) y devuelve el código de salida y el final de lo que escribió.
///
/// Sin `timeout_secs` espera 2 minutos; como mucho, 10. Al vencer, o al soltar el futuro, se
/// termina todo lo que haya arrancado.
pub async fn run_command(
    root: &Path,
    command: &str,
    timeout_secs: Option<u32>,
) -> Result<String, String> {
    if command.trim().is_empty() {
        return Err("Falta el comando.".into());
    }
    if !root.is_dir() {
        return Err("La carpeta del proyecto ya no existe.".into());
    }
    let limit = timeout_secs.map_or(DEFAULT_TIMEOUT, |secs| {
        Duration::from_secs(u64::from(secs.max(1))).min(MAX_TIMEOUT)
    });
    let mut child = tree::shell(command)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("No se pudo arrancar el comando: {error}"))?;
    let tree = tree::Tree::adopt(&child);
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let waited = async {
        let status = tokio::time::timeout(limit, child.wait()).await;
        // Lo que haya quedado corriendo mantendría abiertas las tuberías.
        drop(tree);
        status
    };
    let (status, out, err) = tokio::join!(waited, tail(out), tail(err));
    let head = match status {
        Ok(Ok(status)) => format!("Código de salida: {}", status.code().unwrap_or(-1)),
        Ok(Err(error)) => return Err(format!("No se pudo esperar el comando: {error}")),
        Err(_) => format!(
            "Cortado a los {} s sin terminar (lo que seguía corriendo se detuvo).",
            limit.as_secs()
        ),
    };
    let mut body = String::from_utf8_lossy(&out).into_owned();
    if !err.is_empty() {
        body.push_str("\n--- stderr ---\n");
        body.push_str(&String::from_utf8_lossy(&err));
    }
    let skip = body.chars().count().saturating_sub(MAX_OUTPUT_CHARS);
    let body: String = body.chars().skip(skip).collect();
    Ok(format!("{head}\n{}", body.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.txt"), "uno\r\nDos\r\ntres\r\n").unwrap();
        dir
    }

    #[test]
    fn paths_never_leave_the_folder() {
        let dir = project();
        let root = dir.path();
        let absolute = root.join("src/a.txt").to_string_lossy().into_owned();
        for path in ["..", "../x", "src/../../x", "/etc/passwd", &absolute, "a:b"] {
            assert!(read_file(root, path, 1).is_err(), "{path}");
            assert!(write_file(root, path, "x").is_err(), "{path}");
        }
        assert!(write_file(root, "nueva/carpeta/b.txt", "x").is_ok());
    }

    #[test]
    fn files_are_listed_searched_read_and_edited() {
        let dir = project();
        let root = dir.path();
        assert_eq!(list_files(root, "").unwrap(), "src/");
        let found = search_files(root, "dos", "").unwrap();
        assert!(found.ends_with("a.txt:2: Dos"), "{found}");
        assert_eq!(read_file(root, "src/a.txt", 3).unwrap(), "tres\n");
        edit_file(root, "src/a.txt", "uno\nDos", "1\n2").unwrap();
        assert_eq!(
            fs::read_to_string(root.join("src/a.txt")).unwrap(),
            "1\r\n2\r\ntres\r\n"
        );
        assert!(edit_file(root, "src/a.txt", "\r\n", "x").is_err());
        assert_eq!(project_instructions(root), None);
        fs::write(root.join("AGENTS.md"), "Hablá claro.").unwrap();
        assert_eq!(project_instructions(root).unwrap().1, "Hablá claro.");
    }

    #[tokio::test]
    async fn abandoning_a_command_also_kills_its_grandchildren() {
        let dir = project();
        // El nieto anota que arrancó y, si sobrevive, deja `tarde.txt`.
        let command = if cfg!(windows) {
            "Set-Content nieto.ps1 'Set-Content vivo.txt 1; Start-Sleep 4; Set-Content tarde.txt 1'; powershell -NoProfile -ExecutionPolicy Bypass -File nieto.ps1"
        } else {
            "sh -c 'echo 1 > vivo.txt; sleep 4; echo 1 > tarde.txt'; true"
        };
        let (started, late) = (dir.path().join("vivo.txt"), dir.path().join("tarde.txt"));
        tokio::select! {
            done = run_command(dir.path(), command, None) => panic!("terminó antes: {done:?}"),
            () = async {
                while !started.exists() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            } => {}
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert!(!late.exists(), "el nieto siguió corriendo");
    }

    #[tokio::test]
    async fn a_command_runs_in_the_folder_and_is_cut_when_late() {
        let dir = project();
        let done = run_command(dir.path(), "echo hola; exit 3", None)
            .await
            .unwrap();
        assert!(done.starts_with("Código de salida: 3"), "{done}");
        assert!(done.contains("hola"), "{done}");
        let sleep = if cfg!(windows) {
            "Start-Sleep 30"
        } else {
            "sleep 30"
        };
        let cut = run_command(dir.path(), sleep, Some(1)).await.unwrap();
        assert!(cut.starts_with("Cortado"), "{cut}");
    }
}

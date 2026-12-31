//! Lo que el agente hace dentro de la carpeta de un proyecto vinculado a un chat: mirar,
//! leer, escribir y ejecutar ([ADR-0019](../../../Docs/adr/0019-chats-de-proyecto.md)).
//!
//! Un archivo existente solo se reemplaza o edita si ese chat leyó su contenido actual
//! ([`Reads`]), y se escribe en un temporal que lo sustituye de una vez.
//!
//! Las rutas de archivos quedan confinadas a la carpeta. Los comandos **no**: arrancan ahí,
//! pero pueden hacer todo lo que puede la persona; los frena el nivel de aprobación del chat.
//!
//! Todas las funciones devuelven texto para el modelo; el `Err` es el motivo por el que no se
//! pudo, también redactado para él.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use sha2::{Digest as _, Sha256};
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
const MAX_REMEMBERED_READS: usize = 2_000;
const BOM: char = '\u{feff}';
/// Carpetas generadas o ajenas que una búsqueda no recorre.
pub(crate) const SKIPPED: [&str; 8] = [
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
pub(crate) fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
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

type Fingerprint = [u8; 32];

/// Lo que cada chat vio por última vez de cada archivo. Vive en memoria: al reabrir la app
/// hay que leer de nuevo antes de cambiar.
#[derive(Debug, Default)]
pub struct Reads(Mutex<HashMap<(String, PathBuf), Fingerprint>>);

impl Reads {
    fn record(&self, chat: &str, path: &Path, text: &str) {
        if let Ok(mut all) = self.0.lock() {
            // Olvidar de más solo obliga a releer.
            if all.len() >= MAX_REMEMBERED_READS {
                all.clear();
            }
            let print = Sha256::digest(text.as_bytes()).into();
            all.insert((chat.to_owned(), path.to_owned()), print);
        }
    }

    /// El contenido actual de `path`, solo si `chat` ya lo vio tal cual está.
    fn unchanged(&self, chat: &str, path: &Path) -> Result<String, String> {
        let text = read_text(path)?;
        let seen = self
            .0
            .lock()
            .ok()
            .and_then(|all| all.get(&(chat.to_owned(), path.to_owned())).copied());
        match seen {
            None => Err("El archivo ya existe y no lo leíste: no se escribió. Leelo con read_file y volvé a pedir el cambio.".into()),
            Some(print) if print != Fingerprint::from(Sha256::digest(text.as_bytes())) => Err("El archivo cambió desde que lo leíste: no se escribió. Volvé a leerlo y rehacé el cambio sobre lo que dice ahora.".into()),
            Some(_) => Ok(text),
        }
    }
}

/// Escribe en un temporal de la misma carpeta y lo pone en el lugar de `target`: un corte o un
/// disco lleno dejan el archivo anterior entero. Conserva sus permisos.
fn replace(target: &Path, content: &str) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let failed = |_| "No se pudo escribir el archivo.".to_owned();
    let parent = target.parent().ok_or("No se pudo escribir el archivo.")?;
    let permissions = fs::metadata(target).ok().map(|meta| meta.permissions());
    if permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err("El archivo es de solo lectura.".into());
    }
    let temporary = parent.join(format!(
        ".boetos-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(failed)
}

/// Las líneas de `text` con su fin (`\r\n`, `\n` o nada en la última).
fn lines_with_ends(text: &str) -> Vec<(&str, &str)> {
    text.split_inclusive('\n')
        .map(|line| match line.strip_suffix('\n') {
            Some(body) => match body.strip_suffix('\r') {
                Some(body) => (body, "\r\n"),
                None => (body, "\n"),
            },
            None => (line, ""),
        })
        .collect()
}

/// El fin de línea que más usa `lines`; `\n` si no hay ninguno.
fn usual_end(lines: &[(&str, &str)]) -> &'static str {
    let windows = lines.iter().filter(|(_, end)| *end == "\r\n").count();
    let unix = lines.iter().filter(|(_, end)| *end == "\n").count();
    if windows > unix { "\r\n" } else { "\n" }
}

/// `new` con los fines de línea y la marca BOM de `old`. Las líneas iguales al principio y al
/// final conservan cada una el suyo (los archivos mixtos siguen mixtos); las demás usan el
/// más común.
fn keep_format(old: &str, new: &str) -> String {
    let (bom, old) = match old.strip_prefix(BOM) {
        Some(rest) => (true, rest),
        None => (new.starts_with(BOM), old),
    };
    let old = lines_with_ends(old);
    let new = lines_with_ends(new.strip_prefix(BOM).unwrap_or(new));
    let same = |a: &(&str, &str), b: &(&str, &str)| a.0 == b.0;
    let head = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let usual = usual_end(&old);
    let mut out = String::new();
    if bom {
        out.push(BOM);
    }
    for (index, (body, end)) in new.iter().enumerate() {
        out.push_str(body);
        if end.is_empty() {
            continue;
        }
        let kept = if index < head {
            old.get(index)
        } else if index >= new.len() - tail {
            old.get(old.len() + index - new.len())
        } else {
            None
        };
        out.push_str(
            kept.map(|line| line.1)
                .filter(|end| !end.is_empty())
                .unwrap_or(usual),
        );
    }
    out
}

/// Cuántas líneas tiene el archivo que [`write_file`] reemplazaría; `None` si lo crearía.
pub fn replaced_lines(root: &Path, path: &str) -> Option<usize> {
    let target = resolve(root, path).ok()?;
    let bytes = target.is_file().then(|| fs::read(target).ok())??;
    Some(String::from_utf8_lossy(&bytes).lines().count())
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
    let mut skipped_files = 0;
    let mut skipped_dirs = BTreeSet::new();
    let shown_as = |path: &Path| {
        path.strip_prefix(&root)
            .unwrap_or(path)
            .display()
            .to_string()
    };
    while let Some(current) = pending.pop() {
        if found.len() >= MAX_MATCHES || files >= MAX_SEARCHED_FILES {
            found.push("… hay más: acotá la búsqueda.".into());
            break;
        }
        if current.is_dir() {
            let Ok(entries) = fs::read_dir(&current) else {
                skipped_dirs.insert(shown_as(&current));
                continue;
            };
            let mut children = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                // Los enlaces no se siguen: podrían salir de la carpeta o dar vueltas.
                let link = !entry.file_type().is_ok_and(|kind| !kind.is_symlink());
                if link || SKIPPED.iter().any(|skip| entry.file_name() == *skip) && path.is_dir() {
                    skipped_dirs.insert(shown_as(&path));
                } else {
                    children.push(path);
                }
            }
            children.sort_by(|a, b| b.cmp(a));
            pending.extend(children);
            continue;
        }
        files += 1;
        if fs::metadata(&current).is_ok_and(|meta| meta.len() > MAX_SEARCHED_BYTES) {
            skipped_files += 1;
            continue;
        }
        let Ok(text) = read_text(&current) else {
            skipped_files += 1;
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
    let mut omitted = Vec::new();
    if skipped_files > 0 {
        omitted.push(format!(
            "{skipped_files} archivo(s) (binarios o demasiado grandes)"
        ));
    }
    if !skipped_dirs.is_empty() {
        let names: Vec<String> = skipped_dirs.into_iter().collect();
        omitted.push(format!("carpetas o enlaces: {}", names.join(", ")));
    }
    let mut out = if found.is_empty() {
        "Sin coincidencias.".to_owned()
    } else {
        clip_chars(&found.join("\n"), MAX_OUTPUT_CHARS)
    };
    if !omitted.is_empty() {
        let note = format!("No se buscó en {}.", omitted.join("; "));
        out.push('\n');
        out.push_str(&clip_chars(&note, 600));
    }
    Ok(out)
}

/// Un archivo de texto desde la línea `from` (la primera es 1), hasta donde entre.
pub fn read_file(
    reads: &Reads,
    chat: &str,
    root: &Path,
    path: &str,
    from: u32,
) -> Result<String, String> {
    let target = resolve(root, path)?;
    let text = read_text(&target)?;
    reads.record(chat, &target, &text);
    let text = text.strip_prefix(BOM).unwrap_or(&text);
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

/// Crea un archivo, con sus carpetas, o reemplaza uno que `chat` leyó y no cambió desde
/// entonces. Al reemplazar conserva sus fines de línea y su BOM.
///
/// # Errores
/// Motivo para el modelo; en particular, si el archivo existe y no se leyó o cambió.
pub fn write_file(
    reads: &Reads,
    chat: &str,
    root: &Path,
    path: &str,
    content: &str,
) -> Result<String, String> {
    if content.len() > MAX_WRITE_BYTES {
        return Err("Es demasiado contenido para un solo archivo.".into());
    }
    let target = resolve(root, path)?;
    let content = if target.exists() {
        keep_format(&reads.unchanged(chat, &target)?, content)
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|_| "No se pudo escribir el archivo.".to_owned())?;
        }
        content.to_owned()
    };
    replace(&target, &content)?;
    reads.record(chat, &target, &content);
    Ok(format!("Escrito {path} ({} bytes).", content.len()))
}

/// Reemplaza `old` por `new` en un archivo que `chat` leyó y no cambió; `old` tiene que
/// aparecer una sola vez. Se compara sin mirar los fines de línea, y lo que queda fuera del
/// reemplazo no cambia ni un byte.
///
/// # Errores
/// Motivo para el modelo, como en [`write_file`].
pub fn edit_file(
    reads: &Reads,
    chat: &str,
    root: &Path,
    path: &str,
    old: &str,
    new: &str,
) -> Result<String, String> {
    let target = resolve(root, path)?;
    let text = reads.unchanged(chat, &target)?;
    let old = old.replace("\r\n", "\n");
    if old.is_empty() {
        return Err("«old» no puede estar vacío.".into());
    }
    // El texto sin `\r` de fin de línea, y dónde estaba cada uno.
    let mut plain = String::with_capacity(text.len());
    let mut removed = Vec::new();
    for (index, part) in text.split("\r\n").enumerate() {
        if index > 0 {
            removed.push(plain.len());
            plain.push('\n');
        }
        plain.push_str(part);
    }
    let start = match plain.matches(&old).count() {
        0 => return Err("«old» no está en el archivo: leelo y copiá el texto exacto.".into()),
        1 => plain.find(&old).unwrap_or_default(),
        times => {
            return Err(format!(
                "«old» aparece {times} veces: sumale contexto para que sea único."
            ));
        }
    };
    let original = |at: usize| at + removed.partition_point(|&position| position < at);
    let (from, to) = (original(start), original(start + old.len()));
    let inside = lines_with_ends(&text[from..to]);
    let end = if inside.iter().any(|line| !line.1.is_empty()) {
        usual_end(&inside)
    } else {
        usual_end(&lines_with_ends(&text))
    };
    let new = new.replace("\r\n", "\n").replace('\n', end);
    let edited = format!("{}{new}{}", &text[..from], &text[to..]);
    replace(&target, &edited)?;
    reads.record(chat, &target, &edited);
    Ok(format!("Editado {path}."))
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
        let reads = Reads::default();
        for path in ["..", "../x", "src/../../x", "/etc/passwd", &absolute, "a:b"] {
            assert!(read_file(&reads, "c", root, path, 1).is_err(), "{path}");
            assert!(write_file(&reads, "c", root, path, "x").is_err(), "{path}");
        }
        assert!(write_file(&reads, "c", root, "nueva/carpeta/b.txt", "x").is_ok());
    }

    #[test]
    fn files_are_listed_searched_read_and_edited() {
        let dir = project();
        let root = dir.path();
        assert_eq!(list_files(root, "").unwrap(), "src/");
        let found = search_files(root, "dos", "").unwrap();
        assert!(found.ends_with("a.txt:2: Dos"), "{found}");
        let reads = Reads::default();
        assert_eq!(
            read_file(&reads, "c", root, "src/a.txt", 3).unwrap(),
            "tres\n"
        );
        edit_file(&reads, "c", root, "src/a.txt", "uno\nDos", "1\n2").unwrap();
        assert_eq!(
            fs::read_to_string(root.join("src/a.txt")).unwrap(),
            "1\r\n2\r\ntres\r\n"
        );
        assert!(edit_file(&reads, "c", root, "src/a.txt", "\r\n", "x").is_err());
        assert_eq!(project_instructions(root), None);
        fs::write(root.join("AGENTS.md"), "Hablá claro.").unwrap();
        assert_eq!(project_instructions(root).unwrap().1, "Hablá claro.");
    }

    fn put(root: &Path, content: &[u8]) -> (Reads, PathBuf) {
        let file = root.join("src/a.txt");
        fs::write(&file, content).unwrap();
        let reads = Reads::default();
        read_file(&reads, "c", root, "src/a.txt", 1).unwrap();
        (reads, file)
    }

    #[test]
    fn a_file_changed_or_never_read_is_not_overwritten() {
        let dir = project();
        let root = dir.path();
        let reads = Reads::default();
        let refused = write_file(&reads, "c", root, "src/a.txt", "x").unwrap_err();
        assert!(refused.contains("no lo leíste"), "{refused}");
        let refused = edit_file(&reads, "c", root, "src/a.txt", "uno", "1").unwrap_err();
        assert!(refused.contains("no lo leíste"), "{refused}");
        let (reads, file) = put(root, b"antes\n");
        // Lo que leyó otro chat no vale.
        assert!(write_file(&reads, "otro", root, "src/a.txt", "x").is_err());
        fs::write(&file, "de la persona\n").unwrap();
        for refused in [
            write_file(&reads, "c", root, "src/a.txt", "x").unwrap_err(),
            edit_file(&reads, "c", root, "src/a.txt", "persona", "x").unwrap_err(),
        ] {
            assert!(refused.contains("cambió"), "{refused}");
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "de la persona\n");
        // Releído, sí; y lo recién escrito cuenta como visto.
        read_file(&reads, "c", root, "src/a.txt", 1).unwrap();
        write_file(&reads, "c", root, "src/a.txt", "uno").unwrap();
        write_file(&reads, "c", root, "src/a.txt", "dos").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "dos");
        assert_eq!(replaced_lines(root, "src/a.txt"), Some(1));
        assert_eq!(replaced_lines(root, "no-existe.txt"), None);
        // Un archivo nuevo no necesita lectura y no quedan temporales.
        write_file(&reads, "c", root, "src/b.txt", "nuevo").unwrap();
        assert_eq!(list_files(root, "src").unwrap(), "a.txt\nb.txt");
    }

    #[test]
    fn a_failed_write_leaves_the_previous_file_whole() {
        let dir = project();
        let (reads, file) = put(dir.path(), b"antes\n");
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions.clone()).unwrap();
        assert!(write_file(&reads, "c", dir.path(), "src/a.txt", "x").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "antes\n");
        assert_eq!(list_files(dir.path(), "src").unwrap(), "a.txt");
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).unwrap();
    }

    #[test]
    fn line_endings_and_bom_are_kept_even_when_mixed() {
        let dir = project();
        let root = dir.path();
        let (reads, file) = put(root, "\u{feff}uno\r\ndos\ntres\r\ncuatro\r\n".as_bytes());
        edit_file(&reads, "c", root, "src/a.txt", "dos\ntres", "2\n3").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "\u{feff}uno\r\n2\n3\r\ncuatro\r\n"
        );
        write_file(&reads, "c", root, "src/a.txt", "uno\n2\nnueva\ncuatro\n").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "\u{feff}uno\r\n2\nnueva\r\ncuatro\r\n"
        );
        let (reads, file) = put(root, b"a\nb\n");
        write_file(&reads, "c", root, "src/a.txt", "a\r\nc\r\n").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"a\nc\n");
    }

    #[test]
    fn a_search_says_what_it_did_not_look_at() {
        let dir = project();
        let root = dir.path();
        fs::create_dir(root.join("build")).unwrap();
        fs::write(root.join("build/x.txt"), "aguja").unwrap();
        fs::write(root.join("binario"), [0xff, 0x00]).unwrap();
        let found = search_files(root, "aguja", "").unwrap();
        assert!(found.starts_with("Sin coincidencias."), "{found}");
        assert!(
            found.contains("1 archivo(s)") && found.contains("build"),
            "{found}"
        );
    }

    #[test]
    fn text_that_is_not_utf8_is_left_alone() {
        let dir = project();
        let file = dir.path().join("src/a.txt");
        fs::write(&file, [0xff, 0xfe]).unwrap();
        let reads = Reads::default();
        assert!(read_file(&reads, "c", dir.path(), "src/a.txt", 1).is_err());
        assert!(write_file(&reads, "c", dir.path(), "src/a.txt", "x").is_err());
        assert_eq!(fs::read(&file).unwrap(), [0xff, 0xfe]);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_that_leaves_the_folder_is_not_written_through() {
        let dir = project();
        let outside = tempfile::tempdir().unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", "fuera"])
            .arg(outside.path())
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let reads = Reads::default();
        assert!(write_file(&reads, "c", dir.path(), "fuera/x.txt", "x").is_err());
        assert!(!outside.path().join("x.txt").exists());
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

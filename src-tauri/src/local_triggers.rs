//! Disparadores locales de workflows (TK #62): webhook en loopback y carpeta
//! vigilada.
//!
//! El servidor escucha solo en 127.0.0.1 (puerto fijo 47821): ninguna otra
//! máquina puede llegar, y aun así cada POST pide el token del workflow
//! (`x-boetos-token`), guardado en el almacén del SO. La ventana de workflows
//! lo genera y lo muestra esa única vez. La carpeta vigilada se sondea cada segundo sin
//! dependencias nuevas (sin watcher del sistema operativo): alcanza, con
//! debounce, para los disparadores de `trigger.file_watch` activos.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

use boetos_workflows::engine::{
    host::webhook_token_matches,
    scheduler::{FireOutcome, Scheduler},
};
use tauri::{Manager, WebviewWindow};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use uuid::Uuid;

use crate::{
    contract::WORKFLOWS_LABEL,
    credential_ipc::DesktopCredentials,
    credentials::{CredentialError, CredentialStore},
};

/// Puerto del webhook local. Fijo para que quien envía no tenga que cambiar
/// la URL en cada arranque; solo loopback.
pub const WEBHOOK_PORT: u16 = 47821;
/// Tope del cuerpo de un POST.
const MAX_BODY: usize = 64 * 1024;
/// Tope de la zona de cabeceras.
const MAX_HEAD: usize = 16 * 1024;
/// Tope de entradas al vigilar una carpeta.
const MAX_SCAN: usize = 5000;
/// Profundidad máxima al recorrer la carpeta vigilada.
const MAX_DEPTH: usize = 4;

/// Referencia del token de webhook de un workflow en el almacén del SO.
fn token_ref(workflow_id: &str) -> String {
    format!("workflow-webhook-{workflow_id}")
}

/// Genera el token del workflow; el anterior, si había, deja de valer enseguida.
///
/// # Errores
/// Texto estable si el almacén del SO rechaza la operación.
fn new_token(store: &CredentialStore, workflow_id: &str) -> Result<String, String> {
    let token = Uuid::new_v4().to_string();
    store
        .set(&token_ref(workflow_id), &token)
        .map_err(|_| "no se pudo guardar el token del webhook".to_owned())?;
    Ok(token)
}

/// Si el pedido trae el token del workflow. Sin token generado no entra nadie.
///
/// # Errores
/// El almacén del SO no respondió.
fn authorized(
    store: &CredentialStore,
    workflow_id: &str,
    received: Option<&str>,
) -> Result<bool, CredentialError> {
    Ok(match (store.get(&token_ref(workflow_id)), received) {
        (Ok(Some(expected)), Some(received)) => webhook_token_matches(expected.expose(), received),
        (Ok(_), _) | (Err(CredentialError::InvalidReference), _) => false,
        (Err(error), _) => return Err(error),
    })
}

/// Genera un token de webhook nuevo y lo devuelve por única vez: no hay comando
/// que vuelva a leerlo. Solo la ventana de workflows.
///
/// # Errores
/// `"forbidden"` desde otra ventana; texto si el almacén del SO falla.
#[tauri::command]
pub async fn workflow_webhook_token(window: WebviewWindow, id: String) -> Result<String, String> {
    if window.label() != WORKFLOWS_LABEL {
        return Err("forbidden".into());
    }
    let store = window.app_handle().state::<DesktopCredentials>().store();
    tauri::async_runtime::spawn_blocking(move || new_token(&store, &id))
        .await
        .map_err(|_| "no se pudo guardar el token del webhook".to_owned())?
}

/// Si el workflow ya tiene un token de webhook, sin mostrarlo.
///
/// # Errores
/// `"forbidden"` desde otra ventana; texto si el almacén del SO falla.
#[tauri::command]
pub async fn workflow_webhook_status(window: WebviewWindow, id: String) -> Result<bool, String> {
    if window.label() != WORKFLOWS_LABEL {
        return Err("forbidden".into());
    }
    let store = window.app_handle().state::<DesktopCredentials>().store();
    tauri::async_runtime::spawn_blocking(move || {
        store.get(&token_ref(&id)).map(|token| token.is_some())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| "no se pudo consultar el token del webhook".to_owned())
}

/// Arranca el servidor de webhook y el watcher de carpetas. Los dispara
/// `workflow_ipc::setup` junto al planificador.
pub fn spawn(scheduler: Scheduler, credentials: Arc<CredentialStore>) {
    let http_scheduler = scheduler.clone();
    let http_credentials = Arc::clone(&credentials);
    tauri::async_runtime::spawn(async move {
        match TcpListener::bind(("127.0.0.1", WEBHOOK_PORT)).await {
            Ok(listener) => {
                log_info!("workflows: webhook local en 127.0.0.1:{WEBHOOK_PORT}");
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        continue;
                    };
                    let scheduler = http_scheduler.clone();
                    let credentials = Arc::clone(&http_credentials);
                    tauri::async_runtime::spawn(async move {
                        serve_connection(stream, &scheduler, &credentials).await;
                    });
                }
            }
            Err(error) => {
                log_warn!(
                    "workflows: no se pudo abrir el webhook local en {WEBHOOK_PORT}: {error}"
                );
            }
        }
    });
    tauri::async_runtime::spawn(watch_loop(scheduler));
}

/// Un pedido HTTP ya leído.
struct Request {
    method: String,
    path: String,
    token: Option<String>,
    body: Vec<u8>,
}

/// Lee un pedido completo (cabeceras y cuerpo acotados) de una conexión.
async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<Request> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos + 4;
        }
        if buffer.len() > MAX_HEAD {
            return None;
        }
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return None,
            Ok(Ok(read)) => buffer.extend_from_slice(&chunk[..read]),
        }
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut content_length = 0usize;
    let mut token = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            content_length = value.parse().unwrap_or(0);
        } else if name == "x-boetos-token" {
            token = Some(value.to_owned());
        }
    }
    if content_length > MAX_BODY {
        return Some(Request {
            method,
            path,
            token,
            body: vec![0xFF; MAX_BODY + 1],
        });
    }
    let mut body = buffer[head_end..].to_vec();
    while body.len() < content_length {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(read)) => body.extend_from_slice(&chunk[..read]),
        }
    }
    body.truncate(content_length);
    Some(Request {
        method,
        path,
        token,
        body,
    })
}

/// Responde y cierra: el cuerpo nunca viaja de vuelta.
async fn respond(stream: &mut tokio::net::TcpStream, status: u16, reason: &str) {
    let text =
        format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Atiende un POST con token: ruta, token y cuerpo válidos o rechazo con el
/// código que corresponde a cada caso.
async fn serve_connection(
    mut stream: tokio::net::TcpStream,
    scheduler: &Scheduler,
    credentials: &CredentialStore,
) {
    let Some(request) = read_request(&mut stream).await else {
        return respond(&mut stream, 400, "Bad Request").await;
    };
    if request.method != "POST" {
        return respond(&mut stream, 405, "Method Not Allowed").await;
    }
    let path = request.path.split('?').next().unwrap_or_default();
    let mut segments = path.split('/');
    let route = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    );
    let (Some(""), Some("w"), Some(workflow_id), Some(trigger_id), None) = route else {
        return respond(&mut stream, 404, "Not Found").await;
    };
    if request.body.len() > MAX_BODY {
        return respond(&mut stream, 413, "Content Too Large").await;
    }
    match authorized(credentials, workflow_id, request.token.as_deref()) {
        Ok(true) => {}
        Ok(false) => return respond(&mut stream, 401, "Unauthorized").await,
        Err(_) => return respond(&mut stream, 500, "Internal Server Error").await,
    }
    let body: serde_json::Value = match serde_json::from_slice(&request.body) {
        Ok(value) => value,
        Err(_) => return respond(&mut stream, 400, "Bad Request").await,
    };
    match scheduler.webhook(workflow_id, trigger_id, body).await {
        Ok(FireOutcome::Fired) => respond(&mut stream, 202, "Accepted").await,
        Ok(FireOutcome::NotFound) => respond(&mut stream, 404, "Not Found").await,
        Ok(FireOutcome::Invalid(_)) => respond(&mut stream, 400, "Bad Request").await,
        Ok(FireOutcome::Skipped) => respond(&mut stream, 409, "Conflict").await,
        Err(_) => respond(&mut stream, 500, "Internal Server Error").await,
    }
}

// ---- Carpeta vigilada -------------------------------------------------------

/// Huella de un archivo: (modificado en segundos Unix, tamaño en bytes).
type Fingerprint = (u64, u64);
type Snapshot = HashMap<PathBuf, Fingerprint>;
/// Cambios acumulados de un disparador mientras corre el debounce:
/// (último cambio, eventos con sus rutas).
type Pending = (Instant, Vec<(String, PathBuf)>);

/// Recorre la ruta (tope de entradas y profundidad) y devuelve las huellas de
/// los archivos que coinciden con el glob.
fn scan(root: &Path, glob: Option<&str>) -> Snapshot {
    fn visit(dir: &Path, base: &Path, glob: Option<&str>, depth: usize, out: &mut Snapshot) {
        if out.len() >= MAX_SCAN {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if out.len() >= MAX_SCAN {
                return;
            }
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                if depth < MAX_DEPTH {
                    visit(&path, base, glob, depth + 1, out);
                }
                continue;
            }
            let relative = path.strip_prefix(base).unwrap_or(&path);
            let relative_text = relative.to_string_lossy().replace('\\', "/");
            if glob.is_some_and(|pattern| !glob_match(pattern, &relative_text)) {
                continue;
            }
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_secs());
            out.insert(path, (modified, metadata.len()));
        }
    }
    let mut out = Snapshot::new();
    let metadata = std::fs::metadata(root);
    match metadata {
        Ok(meta) if meta.is_file() => {
            let name = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if glob.is_none_or(|pattern| glob_match(pattern, &name)) {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| elapsed.as_secs());
                out.insert(root.to_path_buf(), (modified, meta.len()));
            }
        }
        Ok(_) => visit(root, root, glob, 0, &mut out),
        Err(_) => {}
    }
    out
}

/// Los cambios entre dos fotos: `(evento, ruta)` con `created`, `modified` o
/// `deleted`, filtrados por los eventos que el disparador escucha.
fn diff_events(before: &Snapshot, now: &Snapshot, wanted: &[String]) -> Vec<(String, PathBuf)> {
    let mut events = Vec::new();
    for (path, fingerprint) in now {
        match before.get(path) {
            None if wanted.iter().any(|event| event == "created") => {
                events.push(("created".to_owned(), path.clone()));
            }
            Some(previous) if previous != fingerprint && wanted.iter().any(|e| e == "modified") => {
                events.push(("modified".to_owned(), path.clone()));
            }
            _ => {}
        }
    }
    for path in before.keys() {
        if !now.contains_key(path) && wanted.iter().any(|event| event == "deleted") {
            events.push(("deleted".to_owned(), path.clone()));
        }
    }
    events
}

/// Coincidencia de glob por segmentos: `*` no cruza `/`, `**` sí. Sin
/// distinción de mayúsculas (las rutas de Windows no la tienen).
fn glob_match(pattern: &str, path: &str) -> bool {
    fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
        if pattern.is_empty() {
            return path.is_empty();
        }
        if pattern[0] == "**" {
            return (0..=path.len()).any(|skip| segments_match(&pattern[1..], &path[skip..]));
        }
        if path.is_empty() {
            return false;
        }
        segment_match(pattern[0], path[0]) && segments_match(&pattern[1..], &path[1..])
    }
    fn segment_match(pattern: &str, text: &str) -> bool {
        let (pattern, text) = (pattern.to_ascii_lowercase(), text.to_ascii_lowercase());
        let (p, t) = (pattern.as_bytes(), text.as_bytes());
        let (mut pi, mut ti) = (0usize, 0usize);
        let (mut star, mut retry) = (usize::MAX, 0usize);
        while ti < t.len() {
            if pi < p.len() && p[pi] == b'*' {
                star = pi;
                retry = ti;
                pi += 1;
            } else if pi < p.len() && p[pi] == t[ti] {
                pi += 1;
                ti += 1;
            } else if star != usize::MAX {
                pi = star + 1;
                retry += 1;
                ti = retry;
            } else {
                return false;
            }
        }
        while pi < p.len() && p[pi] == b'*' {
            pi += 1;
        }
        pi == p.len()
    }
    let pattern = pattern.replace('\\', "/");
    let path = path.replace('\\', "/");
    segments_match(
        &pattern.split('/').collect::<Vec<_>>(),
        &path.split('/').collect::<Vec<_>>(),
    )
}

/// Sondea cada segundo las carpetas de los `trigger.file_watch` activos y
/// dispara con debounce. La primera foto de cada disparador solo establece
/// la base.
async fn watch_loop(scheduler: Scheduler) {
    let mut snapshots: HashMap<(String, String), Snapshot> = HashMap::new();
    let mut pending: HashMap<(String, String), Pending> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let specs = match scheduler.watch_triggers().await {
            Ok(specs) => specs,
            Err(error) => {
                log_warn!("workflows: no se pudieron leer las carpetas vigiladas: {error}");
                continue;
            }
        };
        let live: std::collections::HashSet<(String, String)> = specs
            .iter()
            .map(|spec| (spec.workflow_id.clone(), spec.trigger_id.clone()))
            .collect();
        snapshots.retain(|key, _| live.contains(key));
        pending.retain(|key, _| live.contains(key));
        for spec in &specs {
            let key = (spec.workflow_id.clone(), spec.trigger_id.clone());
            let now = scan(Path::new(&spec.path), spec.glob.as_deref());
            let Some(previous) = snapshots.insert(key.clone(), now.clone()) else {
                continue; // Primera foto: solo base.
            };
            let events = diff_events(&previous, &now, &spec.events);
            if !events.is_empty() {
                let entry = pending
                    .entry(key)
                    .or_insert_with(|| (Instant::now(), Vec::new()));
                entry.0 = Instant::now();
                for event in events {
                    if !entry.1.contains(&event) {
                        entry.1.push(event);
                    }
                }
            }
        }
        let ready: Vec<_> = pending
            .iter()
            .filter(|((workflow_id, trigger_id), (last_change, _))| {
                let debounce = specs
                    .iter()
                    .find(|spec| &spec.workflow_id == workflow_id && &spec.trigger_id == trigger_id)
                    .map_or(2, |spec| spec.debounce_secs);
                last_change.elapsed() >= Duration::from_secs(debounce)
            })
            .map(|(key, (_, events))| (key.clone(), events.clone()))
            .collect();
        for ((workflow_id, trigger_id), events) in ready {
            pending.remove(&(workflow_id.clone(), trigger_id.clone()));
            for (event, path) in events {
                let path = path.to_string_lossy().into_owned();
                if let Err(error) = scheduler
                    .file_watch(&workflow_id, &trigger_id, &event, &path)
                    .await
                {
                    log_warn!("workflows: no se pudo disparar la carpeta vigilada: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec_events(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn glob_covers_star_and_double_star() {
        assert!(glob_match("*.txt", "nota.txt"));
        assert!(!glob_match("*.txt", "sub/nota.txt"));
        assert!(glob_match("**/*.txt", "sub/nota.txt"));
        assert!(glob_match("**/*.txt", "nota.txt"));
        assert!(glob_match("sub/*.md", "sub/guia.md"));
        assert!(!glob_match("sub/*.md", "guia.md"));
        assert!(
            glob_match("*.PDF", "informe.pdf"),
            "sin distinción de mayúsculas"
        );
        assert!(!glob_match("*.txt", "nota.md"));
    }

    #[test]
    fn diff_reports_created_modified_and_deleted() {
        let mut before = Snapshot::new();
        before.insert(PathBuf::from("a.txt"), (1, 10));
        before.insert(PathBuf::from("b.txt"), (1, 10));
        before.insert(PathBuf::from("c.txt"), (1, 10));
        let mut now = Snapshot::new();
        now.insert(PathBuf::from("a.txt"), (2, 10));
        now.insert(PathBuf::from("b.txt"), (1, 10));
        now.insert(PathBuf::from("d.txt"), (1, 5));
        let events = diff_events(
            &before,
            &now,
            &spec_events(&["created", "modified", "deleted"]),
        );
        assert!(
            events.contains(&("modified".to_owned(), PathBuf::from("a.txt"))),
            "{events:?}"
        );
        assert!(
            events.contains(&("created".to_owned(), PathBuf::from("d.txt"))),
            "{events:?}"
        );
        assert!(
            events.contains(&("deleted".to_owned(), PathBuf::from("c.txt"))),
            "{events:?}"
        );
        let only_created = diff_events(&before, &now, &spec_events(&["created"]));
        assert_eq!(
            only_created,
            vec![("created".to_owned(), PathBuf::from("d.txt"))]
        );
    }

    #[test]
    fn only_a_generated_token_opens_the_webhook() {
        let store = CredentialStore::mock();
        let open = |token: Option<&str>| authorized(&store, "correo", token).unwrap();
        // Antes de generarlo no entra nadie, y preguntar no crea uno.
        assert!(!open(None) && !open(Some("")));
        assert!(store.get(&token_ref("correo")).unwrap().is_none());
        let first = new_token(&store, "correo").unwrap();
        assert!(open(Some(&first)) && !open(None));
        let second = new_token(&store, "correo").unwrap();
        assert!(open(Some(&second)) && !open(Some(&first)));
        // Un id que no sirve como referencia se rechaza igual que un token malo.
        assert!(!authorized(&store, "../Otro", Some(&second)).unwrap());
        assert!(!authorized(&store, "otro", Some(&second)).unwrap());
    }
}

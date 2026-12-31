//! Disparadores locales de workflows (TK #62): webhook en loopback y carpeta
//! vigilada.
//!
//! El servidor escucha solo en 127.0.0.1 (puerto fijo 47821): ninguna otra
//! máquina puede llegar, y aun así cada POST pide el token del workflow
//! (`x-boetos-token`), guardado en el almacén del SO. La ventana de workflows
//! lo genera y lo muestra esa única vez. Las carpetas de los disparadores activos se
//! sondean fuera del runtime async. Cada una conserva su última foto válida y una
//! cola en memoria hasta que el motor admite los cambios.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use boetos_workflows::engine::{
    host::webhook_token_matches,
    scheduler::{FireOutcome, Scheduler, WatchSpec},
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_notification::NotificationExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use uuid::Uuid;

use crate::{
    contract::WORKFLOWS_LABEL,
    credential_ipc::DesktopCredentials,
    credentials::{CredentialError, CredentialStore},
    host_text::Text,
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
/// Eventos que conserva en memoria cada disparador, incluidos los que esperan cupo.
const MAX_PENDING: usize = 256;
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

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

/// Arranca el webhook local con el `scheduler` y el almacén de `credentials` del host.
pub fn spawn_webhook(scheduler: Scheduler, credentials: Arc<CredentialStore>) {
    tauri::async_runtime::spawn(async move {
        match TcpListener::bind(("127.0.0.1", WEBHOOK_PORT)).await {
            Ok(listener) => {
                log_info!("workflows: webhook local en 127.0.0.1:{WEBHOOK_PORT}");
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        continue;
                    };
                    let scheduler = scheduler.clone();
                    let credentials = Arc::clone(&credentials);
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
}

/// Arranca el vigilante para `scheduler` y entrega sus avisos a la app del escritorio.
pub fn spawn_watcher(scheduler: Scheduler, app: AppHandle) {
    tauri::async_runtime::spawn(watch_loop(scheduler, app));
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
        Ok(FireOutcome::Skipped | FireOutcome::AtCapacity | FireOutcome::Paused) => {
            respond(&mut stream, 409, "Conflict").await
        }
        Err(_) => respond(&mut stream, 500, "Internal Server Error").await,
    }
}

// ---- Carpeta vigilada -------------------------------------------------------

/// Huella de un archivo: (marca de modificación con la precisión del SO, tamaño en bytes).
type Fingerprint = (SystemTime, u64);
type Snapshot = HashMap<PathBuf, Fingerprint>;
type FileEvent = (String, PathBuf);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanError {
    Unavailable,
    Limit,
}

impl From<std::io::Error> for ScanError {
    fn from(_: std::io::Error) -> Self {
        Self::Unavailable
    }
}

/// Devuelve una foto completa de `root` dentro de la profundidad vigilada.
/// `glob` filtra rutas relativas; `limit` cuenta todas las entradas visitadas.
/// Un fallo de lectura o de presupuesto invalida la foto completa.
fn scan(root: &Path, glob: Option<&str>, limit: usize) -> Result<Snapshot, ScanError> {
    // `remaining` es compartido por todos los niveles; ni directorios ni no coincidencias son gratis.
    fn visit(
        dir: &Path,
        base: &Path,
        glob: Option<&str>,
        depth: usize,
        remaining: &mut usize,
        out: &mut Snapshot,
    ) -> Result<(), ScanError> {
        for entry in std::fs::read_dir(dir)? {
            *remaining = remaining.checked_sub(1).ok_or(ScanError::Limit)?;
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                if depth < MAX_DEPTH {
                    visit(&path, base, glob, depth + 1, remaining, out)?;
                }
                continue;
            }
            let relative = path.strip_prefix(base).unwrap_or(&path);
            if glob.is_some_and(|pattern| !glob_match(pattern, &relative.to_string_lossy())) {
                continue;
            }
            let metadata = entry.metadata()?;
            out.insert(path, (metadata.modified()?, metadata.len()));
        }
        Ok(())
    }
    let mut out = Snapshot::new();
    let metadata = std::fs::metadata(root)?;
    if metadata.is_file() {
        if limit == 0 {
            return Err(ScanError::Limit);
        }
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        if glob.is_none_or(|pattern| glob_match(pattern, &name)) {
            out.insert(root.to_path_buf(), (metadata.modified()?, metadata.len()));
        }
    } else {
        let mut remaining = limit;
        visit(root, root, glob, 0, &mut remaining, &mut out)?;
    }
    Ok(out)
}

/// Los cambios entre dos fotos: `(evento, ruta)` con `created`, `modified` o
/// `deleted`, filtrados por los eventos que el disparador escucha.
fn diff_events(before: &Snapshot, now: &Snapshot, wanted: &[String]) -> Vec<FileEvent> {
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

/// Espera creciente, acotada a un minuto, para una operación que no pudo avanzar.
#[derive(Default)]
struct Retry {
    delay: Duration,
    until: Option<Instant>,
}

impl Retry {
    /// Si a `now` ya puede hacerse el siguiente intento.
    fn ready(&self, now: Instant) -> bool {
        self.until.is_none_or(|until| now >= until)
    }

    /// Pasa al siguiente escalón, contado desde el fallo a `now`.
    fn defer(&mut self, now: Instant) {
        self.delay = (self.delay * 2).clamp(POLL_INTERVAL, MAX_RETRY_DELAY);
        self.until = Some(now + self.delay);
    }
}

struct PendingEvent {
    change: FileEvent,
    ready_at: Instant,
}

/// Foto, cola y avisos del disparador de una versión en particular.
struct FolderWatch {
    spec: WatchSpec,
    snapshot: Option<Snapshot>,
    pending: VecDeque<PendingEvent>,
    scan_retry: Retry,
    dispatch_retry: Retry,
    notice_retry: Retry,
    scan_error: Option<ScanError>,
    unreported_error: Option<ScanError>,
    overflow: u64,
    invalid: u64,
}

impl FolderWatch {
    /// Empieza con una foto sin cebar y sin eventos de la versión anterior.
    fn new(spec: WatchSpec) -> Self {
        Self {
            spec,
            snapshot: None,
            pending: VecDeque::new(),
            scan_retry: Retry::default(),
            dispatch_retry: Retry::default(),
            notice_retry: Retry::default(),
            scan_error: None,
            unreported_error: None,
            overflow: 0,
            invalid: 0,
        }
    }

    /// Aplica una observación a `now`. Un error no reemplaza la última foto ni agrega cambios.
    fn observe(&mut self, result: Result<Snapshot, ScanError>, now: Instant) {
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.scan_retry.defer(now);
                if self.scan_error != Some(error) {
                    self.scan_error = Some(error);
                    self.unreported_error = Some(error);
                }
                return;
            }
        };
        self.scan_error = None;
        self.scan_retry = Retry::default();
        if let Some(previous) = self.snapshot.replace(snapshot)
            && let Some(snapshot) = &self.snapshot
        {
            let mut events = diff_events(&previous, snapshot, &self.spec.events);
            events.sort_unstable_by(|a, b| a.1.cmp(&b.1));
            self.enqueue(events, now);
        }
    }

    /// Encola los cambios de la foto de `now`. Coalesce el mismo cambio en su ventana
    /// de debounce; si se llena la cola, conserva los más antiguos y cuenta los descartados.
    fn enqueue(&mut self, changes: Vec<FileEvent>, now: Instant) {
        let ready_at = now + Duration::from_secs(self.spec.debounce_secs);
        for change in changes {
            if let Some(existing) = self
                .pending
                .iter_mut()
                .rev()
                .find(|item| item.change.1 == change.1)
                && existing.change == change
                && existing.ready_at > now
            {
                existing.ready_at = ready_at;
            } else if self.pending.len() == MAX_PENDING {
                self.overflow = self.overflow.saturating_add(1);
            } else {
                self.pending.push_back(PendingEvent { change, ready_at });
            }
        }
    }

    /// Intenta admitir los eventos listos a `now`. Un fallo temporal conserva el primero
    /// en la cola; un cambio de versión o pausa del workflow vuelve obsoleta la cola.
    async fn dispatch(&mut self, scheduler: &Scheduler, now: Instant) {
        if self.scan_error.is_some() || !self.dispatch_retry.ready(now) {
            return;
        }
        while let Some(item) = self.pending.front().filter(|item| item.ready_at <= now) {
            let (event, path) = &item.change;
            match scheduler
                .file_watch_for(&self.spec, event, &path.to_string_lossy())
                .await
            {
                Ok(FireOutcome::Fired) => {
                    self.pending.pop_front();
                    self.dispatch_retry = Retry::default();
                }
                Ok(FireOutcome::NotFound | FireOutcome::Skipped) => {
                    self.pending.clear();
                    return;
                }
                Ok(FireOutcome::Invalid(_)) => {
                    self.pending.pop_front();
                    self.invalid = self.invalid.saturating_add(1);
                }
                Ok(FireOutcome::AtCapacity | FireOutcome::Paused) => {
                    self.dispatch_retry.defer(now);
                    return;
                }
                Err(error) => {
                    log_warn!("workflows: no se pudo admitir un evento de carpeta: {error}");
                    self.dispatch_retry.defer(now);
                    return;
                }
            }
        }
    }

    /// Guarda un aviso agregado en el historial, y lo devuelve para notificarlo al escritorio
    /// solo si se registró en la versión vigente. Si falla el almacén, se reintenta a partir de `now`.
    async fn report(&mut self, scheduler: &Scheduler, now: Instant) -> Option<String> {
        if !self.notice_retry.ready(now) {
            return None;
        }
        let (message, discarded) = if let Some(error) = self.unreported_error {
            let text = match error {
                ScanError::Unavailable => Text::WatchUnavailable.get().to_owned(),
                ScanError::Limit => format!("{}: {MAX_SCAN}", Text::WatchScanLimit.get()),
            };
            (text, 0)
        } else if self.overflow > 0 {
            (
                format!("{}: {}", Text::WatchOverflow.get(), self.overflow),
                self.overflow,
            )
        } else if self.invalid > 0 {
            (
                format!("{}: {}", Text::WatchInvalid.get(), self.invalid),
                self.invalid,
            )
        } else {
            return None;
        };
        match scheduler
            .note_file_watch(&self.spec, &message, discarded)
            .await
        {
            Ok(recorded) => {
                self.notice_retry = Retry::default();
                if self.unreported_error.take().is_none() {
                    if self.overflow > 0 {
                        self.overflow = 0;
                    } else {
                        self.invalid = 0;
                    }
                }
                recorded.then_some(message)
            }
            Err(error) => {
                log_warn!("workflows: no se pudo registrar un aviso de carpeta: {error}");
                self.notice_retry.defer(now);
                None
            }
        }
    }
}

/// Aplica la lista recién leída. Solo se conserva una foto y su cola si el disparador
/// sigue vigente con la misma configuración y versión.
fn reconcile_watches(current: &mut HashMap<(String, String), FolderWatch>, specs: Vec<WatchSpec>) {
    *current = specs
        .into_iter()
        .map(|spec| {
            let key = (spec.workflow_id.clone(), spec.trigger_id.clone());
            let watch = current
                .remove(&key)
                .filter(|watch| watch.spec == spec)
                .unwrap_or_else(|| FolderWatch::new(spec));
            (key, watch)
        })
        .collect();
}

/// Mantiene un catálogo en memoria y duerme sin sondear si está vacío.
/// Cada recorrido se hace en el pool bloqueante y solo se aplica si la lista sigue vigente.
async fn watch_loop(scheduler: Scheduler, app: AppHandle) {
    let mut changes = scheduler.watch_changes();
    let mut watches = HashMap::new();
    let mut refresh = true;
    loop {
        if refresh {
            changes.borrow_and_update();
            match scheduler.watch_triggers().await {
                Ok(specs) => {
                    reconcile_watches(&mut watches, specs);
                    refresh = false;
                }
                Err(error) => {
                    log_warn!("workflows: no se pudieron leer las carpetas vigiladas: {error}");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            }
        }

        tokio::select! {
            biased;
            change = changes.changed() => {
                if change.is_err() {
                    return;
                }
                refresh = true;
                continue;
            }
            () = tokio::time::sleep(POLL_INTERVAL), if !watches.is_empty() => {}
        }
        for watch in watches.values_mut() {
            if watch.scan_retry.ready(Instant::now()) {
                let path = PathBuf::from(&watch.spec.path);
                let glob = watch.spec.glob.clone();
                let observation = tauri::async_runtime::spawn_blocking(move || {
                    scan(&path, glob.as_deref(), MAX_SCAN)
                })
                .await
                .unwrap_or(Err(ScanError::Unavailable));
                if changes.has_changed().unwrap_or_default() {
                    refresh = true;
                    break;
                }
                watch.observe(observation, Instant::now());
            }
            watch.dispatch(&scheduler, Instant::now()).await;
            if let Some(message) = watch.report(&scheduler, Instant::now()).await {
                let body = format!(
                    "{} · {} · {message}",
                    watch.spec.workflow_name, watch.spec.trigger_id
                );
                if let Err(error) = app
                    .notification()
                    .builder()
                    .title(Text::WatchWarning.get())
                    .body(body)
                    .show()
                {
                    log_warn!("workflows: no se pudo mostrar un aviso de carpeta: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_workflows::{
        Catalog, MemoryWorkflowStore, SaveWorkflow, WorkflowOrigin, WorkflowStatus, WorkflowStore,
        engine::{
            Engine, EngineLimits, MemoryRunStore, RunState, RunStore,
            host::{LlmFailure, LlmReply, LlmRequest, NodeHost},
            scheduler::{MemorySchedulerStore, SchedulerConfig},
        },
    };
    use serde_json::json;
    use std::time::UNIX_EPOCH;
    use tokio::sync::Semaphore;

    struct Scratch(PathBuf);

    impl Scratch {
        /// Crea una carpeta exclusiva para el escenario de archivos.
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("boetos-watch-{}", Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Puerto de prueba: la notificación espera un permiso para que el run siga ocupando cupo.
    struct WaitForSlot(Semaphore);

    #[async_trait::async_trait]
    impl NodeHost for WaitForSlot {
        async fn notify(&self, _key: &str, _title: &str, _body: &str) -> Result<(), String> {
            self.0.acquire().await.unwrap().forget();
            Ok(())
        }
        async fn speak(&self, _key: &str, _text: &str) -> Result<(), String> {
            Err("sin voz en la prueba".into())
        }
        async fn show_in_panel(&self, _key: &str, _title: &str, _body: &str) -> Result<(), String> {
            Err("sin panel en la prueba".into())
        }
        async fn llm(&self, _key: &str, _request: LlmRequest) -> Result<LlmReply, LlmFailure> {
            Err(LlmFailure::NotSent("sin proveedor en la prueba".into()))
        }
    }

    /// Arma un workflow activo con debounce deshabilitado y `simultaneous` cupos globales.
    async fn watch_fixture(
        path: &Path,
        simultaneous: u32,
    ) -> (Scheduler, WatchSpec, Arc<MemoryRunStore>, Arc<WaitForSlot>) {
        let workflows = Arc::new(MemoryWorkflowStore::new());
        let runs = Arc::new(MemoryRunStore::new());
        let host = Arc::new(WaitForSlot(Semaphore::new(0)));
        let path = path.to_string_lossy();
        workflows.save(SaveWorkflow {
            definition: serde_json::from_value(json!({
                "schema":"boetos.workflow/v1", "id":"vigia", "name":"Vigía",
                "permissions":{"fs":{"read":[path],"write":[]}},
                "triggers":[{"id":"carpeta","type":"trigger.file_watch","params":{"path":path,"debounce_secs":0}}],
                "nodes":[{"id":"n","type":"notify.toast","params":{"title":"Prueba","body":"x"}}],
                "edges":[], "concurrency":{"mode":"parallel","max":8},
            })).unwrap(),
            author: WorkflowOrigin::User, now: 1,
        }).await.unwrap();
        workflows
            .set_status("vigia", WorkflowStatus::Approved, 2)
            .await
            .unwrap();
        let engine = Engine::new(
            workflows,
            runs.clone(),
            host.clone(),
            Catalog::builtin(),
            EngineLimits::default(),
        );
        let scheduler = Scheduler::new(
            engine,
            Arc::new(MemorySchedulerStore::new()),
            SchedulerConfig {
                simultaneous,
                ..SchedulerConfig::default()
            },
        );
        scheduler
            .set_status("vigia", WorkflowStatus::Active, 3)
            .await
            .unwrap();
        let spec = scheduler.watch_triggers().await.unwrap().remove(0);
        (scheduler, spec, runs, host)
    }

    /// Espera que se liberen también los permisos que conserva el planificador.
    async fn wait_for_idle(scheduler: &Scheduler) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !scheduler.idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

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
        before.insert(PathBuf::from("a.txt"), (UNIX_EPOCH, 10));
        before.insert(PathBuf::from("b.txt"), (UNIX_EPOCH, 10));
        before.insert(PathBuf::from("c.txt"), (UNIX_EPOCH, 10));
        let mut now = Snapshot::new();
        now.insert(
            PathBuf::from("a.txt"),
            (UNIX_EPOCH + Duration::from_millis(1), 10),
        );
        now.insert(PathBuf::from("b.txt"), (UNIX_EPOCH, 10));
        now.insert(PathBuf::from("d.txt"), (UNIX_EPOCH, 5));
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

    #[tokio::test]
    async fn twenty_copied_files_survive_repeated_capacity_limits() {
        let dir = Scratch::new();
        let (scheduler, spec, runs, host) = watch_fixture(&dir.0, 3).await;
        let now = Instant::now();
        let mut watch = FolderWatch::new(spec);
        watch.observe(scan(&dir.0, None, MAX_SCAN), now);
        for file in 0..20 {
            std::fs::write(dir.0.join(format!("{file:02}.txt")), "nuevo").unwrap();
        }
        watch.observe(scan(&dir.0, None, MAX_SCAN), now);
        watch.dispatch(&scheduler, now).await;
        assert_eq!(runs.list_runs("vigia", 30).await.unwrap().len(), 3);
        assert_eq!(watch.pending.len(), 17);
        watch.dispatch(&scheduler, now).await; // El mismo instante no vuelve a probar el cupo.
        assert_eq!(watch.pending.len(), 17);
        for cycle in 1..=7 {
            host.0.add_permits(3);
            wait_for_idle(&scheduler).await;
            watch
                .dispatch(&scheduler, now + Duration::from_secs(cycle))
                .await;
        }
        assert!(watch.pending.is_empty());
        let records = runs.list_runs("vigia", 30).await.unwrap();
        assert_eq!(records.len(), 20);
        let paths: std::collections::HashSet<_> = records
            .iter()
            .map(|run| run.trigger["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths.len(), 20);
        assert!(records.iter().all(|run| run.state == RunState::Completed));
    }

    #[tokio::test]
    async fn an_unavailable_folder_does_not_generate_deletions_or_new_baseline_events() {
        let dir = Scratch::new();
        let root = dir.0.join("vigilada");
        let away = dir.0.join("fuera");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("igual.txt"), "queda").unwrap();
        std::fs::write(root.join("cambia.txt"), "antes").unwrap();
        let (scheduler, spec, runs, _host) = watch_fixture(&root, 1).await;
        let now = Instant::now();
        let mut watch = FolderWatch::new(spec);
        watch.observe(scan(&root, None, MAX_SCAN), now);
        let before = watch.snapshot.clone();
        std::fs::rename(&root, &away).unwrap();
        watch.observe(scan(&root, None, MAX_SCAN), now + Duration::from_secs(1));
        assert_eq!(watch.snapshot, before);
        assert!(watch.pending.is_empty());
        assert!(watch.report(&scheduler, now).await.is_some());
        assert!(watch.report(&scheduler, now).await.is_none());
        let notice = &runs.list_runs("vigia", 10).await.unwrap()[0];
        assert_eq!(notice.state, RunState::Ignored);
        assert_eq!(
            notice.error.as_deref(),
            Some(format!("carpeta · {}", Text::WatchUnavailable.get()).as_str())
        );

        std::fs::write(away.join("cambia.txt"), "después, con otro largo").unwrap();
        std::fs::write(away.join("nueva.txt"), "nueva").unwrap();
        std::fs::rename(&away, &root).unwrap();
        watch.observe(scan(&root, None, MAX_SCAN), now + Duration::from_secs(2));
        let events: Vec<_> = watch
            .pending
            .iter()
            .map(|item| item.change.clone())
            .collect();
        assert_eq!(
            events,
            [
                ("modified".into(), root.join("cambia.txt")),
                ("created".into(), root.join("nueva.txt")),
            ]
        );
        assert_eq!(watch.scan_error, None);
    }

    #[test]
    fn the_scan_limit_counts_nonmatches_across_directories() {
        let dir = Scratch::new();
        let sub = dir.0.join("sub");
        std::fs::create_dir(&sub).unwrap();
        for file in 0..5 {
            std::fs::write(sub.join(format!("{file}.txt")), "no coincide").unwrap();
        }
        assert_eq!(scan(&dir.0, Some("**/*.pdf"), 5), Err(ScanError::Limit));
        assert!(scan(&dir.0, Some("**/*.pdf"), 6).unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_queue_limit_keeps_older_events_and_records_the_drop_count() {
        let dir = Scratch::new();
        let (scheduler, spec, runs, _host) = watch_fixture(&dir.0, 1).await;
        let now = Instant::now();
        let mut watch = FolderWatch::new(spec.clone());
        watch.enqueue(
            (0..MAX_PENDING + 20)
                .map(|i| ("created".into(), PathBuf::from(i.to_string())))
                .collect(),
            now,
        );
        assert_eq!(watch.pending.len(), MAX_PENDING);
        assert_eq!(
            watch.pending.back().unwrap().change.1,
            PathBuf::from((MAX_PENDING - 1).to_string())
        );
        assert!(watch.report(&scheduler, now).await.is_some());
        assert!(watch.report(&scheduler, now).await.is_none());
        let records = runs.list_runs("vigia", 10).await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].state, RunState::Ignored);
        assert_eq!(records[0].trigger["discarded"], json!(20));
        assert!(
            records[0]
                .error
                .as_ref()
                .unwrap()
                .contains(Text::WatchOverflow.get())
        );
    }

    #[tokio::test]
    async fn reactivation_invalidates_the_cached_folder_without_reusing_its_queue() {
        let dir = Scratch::new();
        let (scheduler, spec, _runs, _host) = watch_fixture(&dir.0, 1).await;
        let mut changes = scheduler.watch_changes();
        let mut watches = HashMap::new();
        reconcile_watches(&mut watches, vec![spec.clone()]);
        let key = (spec.workflow_id.clone(), spec.trigger_id.clone());
        watches
            .get_mut(&key)
            .unwrap()
            .enqueue(vec![("created".into(), "nota.txt".into())], Instant::now());
        scheduler.invalidate_watchers("otro");
        assert!(changes.has_changed().unwrap());
        reconcile_watches(&mut watches, scheduler.watch_triggers().await.unwrap());
        assert_eq!(watches[&key].pending.len(), 1);
        changes.borrow_and_update();
        scheduler
            .set_status("vigia", WorkflowStatus::Paused, 4)
            .await
            .unwrap();
        scheduler
            .set_status("vigia", WorkflowStatus::Active, 5)
            .await
            .unwrap();
        assert!(changes.has_changed().unwrap());
        reconcile_watches(&mut watches, scheduler.watch_triggers().await.unwrap());
        assert!(watches[&key].pending.is_empty());
        assert_ne!(watches[&key].spec.epoch, spec.epoch);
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

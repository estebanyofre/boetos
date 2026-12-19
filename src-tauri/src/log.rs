//! Registro de la app: archivo con rotación, niveles y captura de pánicos.
//!
//! Va a `<datos>/logs/boetos.log` (el directorio de [`crate::data_dir`]), con
//! rotación por tamaño (2 MiB, 5 archivos). Antes de conocer el directorio las
//! líneas se guardan en memoria y se vuelcan al llamar a [`attach`]. En Windows
//! se copian también a la consola del depurador (`OutputDebugString`) cuando hay
//! uno conectado, y en builds de depuración a `stderr`.
//!
//! Nivel: `BOETOS_LOG=error|warn|info|debug` (por defecto `info`).
//!
//! Reglas de contenido: nunca registrar claves, tokens, argumentos de
//! herramientas, diffs, textos de conversación ni cuerpos remotos; solo ids,
//! códigos de error estables, tamaños y duraciones. Cada línea se sanea (sin
//! saltos de línea ni caracteres de control) para que un texto externo no pueda
//! falsificar entradas.

use std::{
    backtrace::Backtrace,
    fmt::Arguments,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use tauri::WebviewWindow;

/// Gravedad de una entrada; el orden decide qué se filtra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN ",
            Self::Info => "INFO ",
            Self::Debug => "DEBUG",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            _ => None,
        }
    }
}

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const KEEP_FILES: usize = 5;
const MAX_PENDING_LINES: usize = 500;
const MAX_MESSAGE_CHARS: usize = 4000;

struct Sink {
    file: Option<File>,
    path: Option<PathBuf>,
    written: u64,
    pending: Vec<String>,
}

struct Logger {
    start: Instant,
    max: Level,
    sink: Mutex<Sink>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Registra un error del host.
#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::log::record($crate::log::Level::Error, module_path!(), format_args!($($arg)*))
    };
}

/// Registra algo anómalo que la app absorbió.
#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::log::record($crate::log::Level::Warn, module_path!(), format_args!($($arg)*))
    };
}

/// Registra un hito normal (arranque, resultados, cierres).
#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::log::record($crate::log::Level::Info, module_path!(), format_args!($($arg)*))
    };
}

/// Registra detalle para diagnóstico; solo con `BOETOS_LOG=debug`.
#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        $crate::log::record($crate::log::Level::Debug, module_path!(), format_args!($($arg)*))
    };
}

/// Inicia el registro y el gancho de pánicos. Debe ser lo primero en `run`.
pub fn init() {
    LOGGER.get_or_init(|| Logger {
        start: Instant::now(),
        max: std::env::var("BOETOS_LOG")
            .ok()
            .and_then(|value| Level::parse(&value))
            .unwrap_or(Level::Info),
        sink: Mutex::new(Sink {
            file: None,
            path: None,
            written: 0,
            pending: Vec::new(),
        }),
    });
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map_or_else(|| "?".to_owned(), |l| format!("{}:{}", l.file(), l.line()));
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(sin mensaje)".into());
        let thread = std::thread::current();
        record(
            Level::Error,
            "panic",
            format_args!(
                "pánico en el hilo {} ({place}): {payload}\n{}",
                thread.name().unwrap_or("sin nombre"),
                Backtrace::force_capture()
            ),
        );
        previous(info);
    }));
    log_info!(
        "proceso iniciado: boetos {} ({})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS
    );
}

/// Abre `<dir>/logs/boetos.log` y vuelca lo acumulado. Falla sin afectar a la
/// app: el registro sigue en memoria y por la consola del depurador.
pub fn attach(dir: &Path) -> std::io::Result<()> {
    let Some(logger) = LOGGER.get() else {
        return Ok(());
    };
    let logs = dir.join("logs");
    fs::create_dir_all(&logs)?;
    let path = logs.join("boetos.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_FILE_BYTES) {
        rotate(&path);
    }
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    let written = file.metadata().map_or(0, |m| m.len());
    let mut sink = logger.sink.lock().unwrap_or_else(|e| e.into_inner());
    sink.file = Some(file);
    sink.path = Some(path.clone());
    sink.written = written;
    for line in std::mem::take(&mut sink.pending) {
        write_line(&mut sink, &line);
    }
    drop(sink);
    log_info!("registro en {}", path.display());
    Ok(())
}

/// Mueve `boetos.log` a `.1`, `.1` a `.2`, … y descarta el más antiguo.
fn rotate(path: &Path) {
    let numbered = |n: usize| PathBuf::from(format!("{}.{n}", path.display()));
    let _ = fs::remove_file(numbered(KEEP_FILES));
    for n in (1..KEEP_FILES).rev() {
        let _ = fs::rename(numbered(n), numbered(n + 1));
    }
    let _ = fs::rename(path, numbered(1));
}

/// Escribe en el archivo rotando si hace falta.
fn write_line(sink: &mut Sink, line: &str) {
    let Some(path) = sink.path.clone() else {
        return;
    };
    if sink.written + line.len() as u64 > MAX_FILE_BYTES {
        sink.file = None;
        rotate(&path);
        sink.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        sink.written = 0;
    }
    if let Some(file) = sink.file.as_mut()
        && file.write_all(line.as_bytes()).is_ok()
    {
        sink.written += line.len() as u64;
    }
}

/// Un texto externo no puede abrir líneas nuevas ni ocultar caracteres: los
/// saltos se escapan (`\n` visible), el resto de controles se descarta y se
/// acota el largo.
fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_MESSAGE_CHARS));
    for (count, ch) in text.chars().enumerate() {
        if count >= MAX_MESSAGE_CHARS {
            out.push('…');
            break;
        }
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push(' '),
            c if c.is_control() => (),
            c => out.push(c),
        }
    }
    out
}

/// `AAAA-MM-DDThh:mm:ss.mmmZ` en UTC, sin dependencias externas.
fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Días desde 1970-01-01 a fecha civil (algoritmo de H. Hinnant).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        now.subsec_millis()
    )
}

#[cfg(windows)]
fn debugger_output(line: &str) {
    unsafe extern "system" {
        fn IsDebuggerPresent() -> i32;
        fn OutputDebugStringW(text: *const u16);
    }
    // SAFETY: funciones de kernel32 sin precondiciones; el búfer termina en NUL.
    unsafe {
        if IsDebuggerPresent() != 0 {
            let wide: Vec<u16> = line.encode_utf16().chain(std::iter::once(0)).collect();
            OutputDebugStringW(wide.as_ptr());
        }
    }
}

#[cfg(not(windows))]
fn debugger_output(_line: &str) {}

/// Punto único de escritura de las macros `log_*`.
pub fn record(level: Level, target: &str, args: Arguments<'_>) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    if level > logger.max {
        return;
    }
    let line = format!(
        "{} {} {} [+{}ms] {}\n",
        timestamp(),
        level.label(),
        target.strip_prefix("boetos::").unwrap_or(target),
        logger.start.elapsed().as_millis(),
        sanitize(&args.to_string())
    );
    debugger_output(&line);
    #[cfg(debug_assertions)]
    eprint!("{line}");
    let mut sink = logger.sink.lock().unwrap_or_else(|e| e.into_inner());
    if sink.path.is_some() {
        write_line(&mut sink, &line);
    } else if sink.pending.len() < MAX_PENDING_LINES {
        sink.pending.push(line);
    }
}

/// Ejecuta `job` y anota inicio y fin con su duración (hitos de arranque).
pub fn stage<T>(label: &str, job: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    log_debug!("{label}: inicio");
    let value = job();
    log_info!("{label}: listo en {} ms", started.elapsed().as_millis());
    value
}

/// Tope de entradas del frontend por minuto: un bucle de errores no inunda el archivo.
const CLIENT_LIMIT_PER_MINUTE: u64 = 60;
static CLIENT_WINDOW: AtomicU64 = AtomicU64::new(0);
static CLIENT_COUNT: AtomicU64 = AtomicU64::new(0);

/// Recibe errores del frontend (`window.onerror`, promesas rechazadas) para que
/// queden junto a los del host. `level` es `error` o `warn`; el mensaje viene de
/// una página y se trata como texto no confiable.
#[tauri::command]
pub fn client_log(window: WebviewWindow, level: String, message: String) {
    let minute = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60;
    if CLIENT_WINDOW.swap(minute, Ordering::AcqRel) != minute {
        CLIENT_COUNT.store(0, Ordering::Release);
    }
    if CLIENT_COUNT.fetch_add(1, Ordering::AcqRel) >= CLIENT_LIMIT_PER_MINUTE {
        return;
    }
    let level = if level == "warn" {
        Level::Warn
    } else {
        Level::Error
    };
    record(
        level,
        &format!("web:{}", window.label()),
        format_args!("{message}"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_escapes_line_breaks_and_drops_controls() {
        assert_eq!(sanitize("a\nb\r\tc\u{7}d"), "a\\nb\\r cd");
        let long = "x".repeat(MAX_MESSAGE_CHARS + 50);
        let cut = sanitize(&long);
        assert_eq!(cut.chars().count(), MAX_MESSAGE_CHARS + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn levels_parse_and_order() {
        assert_eq!(Level::parse(" DEBUG "), Some(Level::Debug));
        assert_eq!(Level::parse("nada"), None);
        assert!(
            Level::Error < Level::Warn && Level::Warn < Level::Info && Level::Info < Level::Debug
        );
    }

    #[test]
    fn timestamp_has_the_expected_shape() {
        let stamp = timestamp();
        assert_eq!(stamp.len(), 24, "{stamp}");
        assert!(stamp.starts_with("20") && stamp.ends_with('Z'));
    }

    #[test]
    fn rotation_keeps_a_bounded_set_of_files() {
        let dir = std::env::temp_dir().join(format!("boetos-log-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("boetos.log");
        for round in 0..(KEEP_FILES + 3) {
            fs::write(&path, format!("ronda {round}")).unwrap();
            rotate(&path);
        }
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), KEEP_FILES, "{names:?}");
        // El más reciente queda en `.1`, el más antiguo conservado en `.5`.
        assert_eq!(
            fs::read_to_string(format!("{}.1", path.display())).unwrap(),
            "ronda 7"
        );
        assert_eq!(
            fs::read_to_string(format!("{}.5", path.display())).unwrap(),
            "ronda 3"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn writing_past_the_limit_rotates_and_keeps_writing() {
        let dir = std::env::temp_dir().join(format!("boetos-log-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("boetos.log");
        let mut sink = Sink {
            file: OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok(),
            path: Some(path.clone()),
            written: MAX_FILE_BYTES - 5,
            pending: Vec::new(),
        };
        write_line(&mut sink, "una línea que no cabe\n");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "una línea que no cabe\n"
        );
        assert!(dir.join("boetos.log.1").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_real_logger_buffers_then_writes_sanitized_lines_to_the_file() {
        init();
        log_warn!("antes de abrir el archivo");
        let dir = std::env::temp_dir().join(format!("boetos-log-{}", uuid::Uuid::new_v4()));
        attach(&dir).unwrap();
        log_error!("falló\nENTRADA FALSA {}", 7);
        log_debug!("no debe aparecer con el nivel por defecto");
        let text = fs::read_to_string(dir.join("logs").join("boetos.log")).unwrap();
        assert!(
            text.contains(" WARN  ") && text.contains("antes de abrir el archivo"),
            "{text}"
        );
        assert!(
            text.contains(" ERROR ") && text.contains("falló\\nENTRADA FALSA 7"),
            "{text}"
        );
        assert!(!text.contains("no debe aparecer"), "{text}");
        assert!(text.lines().all(|l| l.starts_with("20")), "{text}");
        let _ = fs::remove_dir_all(dir);
    }
}

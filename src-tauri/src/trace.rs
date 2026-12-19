//! Trazas de arranque con tiempos, solo con `BOETOS_TRACE_STARTUP=1`.
//!
//! La app gráfica no tiene consola en Windows, así que las marcas van a un
//! archivo (`boetos-startup.log` en el directorio temporal). Sirven para ver si
//! una demora está en el host (módulos de `setup`) o en la carga de la página.

use std::{
    fs::{File, OpenOptions},
    io::Write,
    sync::{Mutex, OnceLock},
    time::Instant,
};

struct Trace {
    start: Instant,
    file: Mutex<File>,
}

static TRACE: OnceLock<Option<Trace>> = OnceLock::new();

/// Activa la traza si la variable está puesta y vacía el archivo anterior.
pub fn init() {
    TRACE.get_or_init(|| {
        std::env::var_os("BOETOS_TRACE_STARTUP")?;
        let path = std::env::temp_dir().join("boetos-startup.log");
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .ok()?;
        Some(Trace {
            start: Instant::now(),
            file: Mutex::new(file),
        })
    });
    mark("proceso iniciado");
}

/// Anota `label` con los milisegundos desde `init`; no hace nada si está apagada.
pub fn mark(label: &str) {
    if let Some(Some(trace)) = TRACE.get()
        && let Ok(mut file) = trace.file.lock()
    {
        let _ = writeln!(
            file,
            "+{:>7} ms  {label}",
            trace.start.elapsed().as_millis()
        );
    }
}

/// Ejecuta `job` y anota cuánto tardó.
pub fn stage<T>(label: &str, job: impl FnOnce() -> T) -> T {
    mark(&format!("{label}: inicio"));
    let value = job();
    mark(&format!("{label}: fin"));
    value
}

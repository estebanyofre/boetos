//! Portapapeles y apertura de direcciones y programas, para los workflows.
//!
//! Nada pasa por un intérprete de comandos. Quien llama ya validó los permisos.

use std::{
    path::Path,
    process::{Command, Stdio},
};

/// Ejecuta una operación del portapapeles fuera del hilo del runtime.
async fn with_clipboard<T: Send + 'static>(
    work: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(&mut arboard::Clipboard::new()?))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("no se pudo usar el portapapeles: {error}"))
}

/// Texto copiado; vacío si el portapapeles no tiene texto.
///
/// # Errores
/// El sistema no deja acceder al portapapeles.
pub async fn clipboard_read() -> Result<String, String> {
    with_clipboard(|clipboard| match clipboard.get_text() {
        Err(arboard::Error::ContentNotAvailable) => Ok(String::new()),
        other => other,
    })
    .await
}

/// Reemplaza el contenido del portapapeles por `text`.
///
/// # Errores
/// El sistema no deja acceder al portapapeles.
pub async fn clipboard_write(text: String) -> Result<(), String> {
    with_clipboard(move |clipboard| clipboard.set_text(text)).await
}

fn spawn(mut command: Command) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("no se pudo abrir: {error}"))
}

/// Abre `url` en el navegador predeterminado.
///
/// # Errores
/// No se pudo lanzar el manejador del sistema.
pub fn url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let (program, args) = ("rundll32", vec!["url.dll,FileProtocolHandler", url]);
    #[cfg(target_os = "macos")]
    let (program, args) = ("open", vec![url]);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let (program, args) = ("xdg-open", vec![url]);
    let mut command = Command::new(program);
    command.args(args);
    spawn(command)
}

/// Abre el programa `path` sin argumentos. En Windows solo `.exe`: un `.bat` o
/// `.cmd` correría dentro de un intérprete de comandos.
///
/// # Errores
/// No existe, no es un programa de ese tipo o no se pudo lanzar.
pub fn app(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("no existe «{}»", path.display()));
    }
    #[cfg(target_os = "macos")]
    let command = {
        let mut command = Command::new("open");
        command.arg("-a").arg(path);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let command = {
        let executable = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        if cfg!(windows) && !(executable && path.is_file()) {
            return Err("en Windows solo se puede abrir un archivo .exe".into());
        }
        let mut command = Command::new(path);
        if let Some(folder) = path.parent() {
            command.current_dir(folder);
        }
        command
    };
    spawn(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_programs_and_scripts_are_not_opened() {
        assert!(app(Path::new("boetos-no-existe.exe")).is_err());
        if cfg!(windows) {
            let script = std::env::temp_dir().join(format!("boetos-{}.cmd", std::process::id()));
            std::fs::write(&script, "exit 0").unwrap();
            assert!(app(&script).unwrap_err().contains(".exe"));
            std::fs::remove_file(script).unwrap();
        }
    }
}

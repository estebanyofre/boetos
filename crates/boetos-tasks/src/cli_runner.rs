//! Ejecución de una herramienta externa dentro de la carpeta de un proyecto.
//!
//! Sin shell: el ejecutable se resuelve en el `PATH` y se lanza directamente
//! con sus argumentos. La salida (stdout y stderr) se entrega por fragmentos y
//! cancelar mata también a los procesos hijos.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
};

use tokio::{io::AsyncReadExt, process::Command};
use tokio_util::sync::CancellationToken;

/// Cómo terminó un proceso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Terminó por sí mismo con ese código (`None` si lo mató una señal).
    Code(Option<i32>),
    /// Se canceló y se lo mató.
    Cancelled,
}

/// Busca `name` en el `PATH` (en Windows prueba `.exe`, `.cmd` y `.bat`).
pub fn find_program(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::split_paths(&paths)
        .flat_map(|dir| suffixes.iter().map(move |s| dir.join(format!("{name}{s}"))))
        .find(|candidate| candidate.is_file())
}

/// Mata un proceso y su descendencia.
async fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status()
            .await;
    }
    let _ = child.kill().await;
}

/// Lanza `program` con `args` en `cwd`, sumando `env` al entorno heredado, y
/// espera a que termine.
///
/// `on_output` recibe texto a medida que llega (con reemplazo de bytes
/// inválidos). Con `cancel` se mata el árbol de procesos y devuelve
/// [`Exit::Cancelled`].
///
/// # Errores
/// `io::Error` si no se puede lanzar (ejecutable ausente, carpeta inválida).
pub async fn run_process(
    program: &Path,
    args: &[String],
    env: &[(&str, &str)],
    cwd: &Path,
    cancel: &CancellationToken,
    on_output: &mut (dyn FnMut(&str) + Send),
) -> io::Result<Exit> {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().copied())
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn()?;
    let mut out = child.stdout.take().expect("stdout piped");
    let mut err = child.stderr.take().expect("stderr piped");
    let (mut out_buf, mut err_buf) = ([0u8; 4096], [0u8; 4096]);
    let (mut out_open, mut err_open) = (true, true);
    while out_open || err_open {
        tokio::select! {
            () = cancel.cancelled() => {
                kill_tree(&mut child).await;
                return Ok(Exit::Cancelled);
            }
            read = out.read(&mut out_buf), if out_open => match read {
                Ok(0) | Err(_) => out_open = false,
                Ok(n) => on_output(&String::from_utf8_lossy(&out_buf[..n])),
            },
            read = err.read(&mut err_buf), if err_open => match read {
                Ok(0) | Err(_) => err_open = false,
                Ok(n) => on_output(&String::from_utf8_lossy(&err_buf[..n])),
            },
        }
    }
    tokio::select! {
        () = cancel.cancelled() => {
            kill_tree(&mut child).await;
            Ok(Exit::Cancelled)
        }
        status = child.wait() => Ok(Exit::Code(status?.code())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> (PathBuf, Vec<String>) {
        if cfg!(windows) {
            (PathBuf::from("cmd"), vec!["/C".into(), script.into()])
        } else {
            (PathBuf::from("sh"), vec!["-c".into(), script.into()])
        }
    }

    #[tokio::test]
    async fn output_and_exit_code_are_reported() {
        let (program, args) = shell("echo hola&& exit 3");
        let mut seen = String::new();
        let exit = run_process(
            &program,
            &args,
            &[],
            &std::env::temp_dir(),
            &CancellationToken::new(),
            &mut |t| seen.push_str(t),
        )
        .await
        .unwrap();
        assert_eq!(exit, Exit::Code(Some(3)));
        assert!(seen.contains("hola"), "{seen:?}");
    }

    #[tokio::test]
    async fn extra_environment_reaches_the_process() {
        let script = if cfg!(windows) {
            "echo %BOETOS_PRUEBA%"
        } else {
            "echo $BOETOS_PRUEBA"
        };
        let (program, args) = shell(script);
        let mut seen = String::new();
        run_process(
            &program,
            &args,
            &[("BOETOS_PRUEBA", "llegó")],
            &std::env::temp_dir(),
            &CancellationToken::new(),
            &mut |t| seen.push_str(t),
        )
        .await
        .unwrap();
        assert!(seen.contains("lleg"), "{seen:?}");
    }

    #[tokio::test]
    async fn cancelling_kills_a_long_process() {
        let (program, args) = if cfg!(windows) {
            (
                PathBuf::from("ping"),
                vec!["-n".into(), "30".into(), "127.0.0.1".into()],
            )
        } else {
            (PathBuf::from("sleep"), vec!["30".into()])
        };
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            trigger.cancel();
        });
        let started = std::time::Instant::now();
        let exit = run_process(
            &program,
            &args,
            &[],
            &std::env::temp_dir(),
            &cancel,
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(exit, Exit::Cancelled);
        assert!(started.elapsed().as_secs() < 10);
    }

    #[tokio::test]
    async fn a_missing_program_is_an_error_not_a_panic() {
        let missing = PathBuf::from("boetos-no-existe-xyz");
        let result = run_process(
            &missing,
            &[],
            &[],
            &std::env::temp_dir(),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .await;
        assert!(result.is_err());
    }

    #[test]
    fn find_program_ignores_unknown_names() {
        assert!(find_program("boetos-no-existe-xyz").is_none());
    }
}

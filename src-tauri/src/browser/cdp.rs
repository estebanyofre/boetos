//! Edge controlado por el protocolo de depuración sobre una **tubería heredada**: no se abre
//! ningún puerto que otro programa pueda usar.

use std::{
    io::{BufRead as _, BufReader, PipeWriter, Write as _},
    os::windows::io::AsRawHandle as _,
    path::PathBuf,
    process::{Child, Command},
    sync::mpsc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use zeroize::Zeroizing;

use super::{Snapshot, Web};

const TIMEOUT: Duration = Duration::from_secs(20);
const GONE: &str = "No se pudo controlar el navegador.";

const SNAPSHOT: &str = include_str!("snapshot.js");
const ACT: &str = include_str!("act.js");
const LOGIN: &str = include_str!("login.js");

struct Session {
    child: Child,
    input: PipeWriter,
    messages: mpsc::Receiver<Value>,
    next: u64,
    session: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    fn call(&mut self, method: &str, params: Value, session: bool) -> Result<Value, String> {
        self.next += 1;
        let mut message = json!({"id": self.next, "method": method, "params": params});
        if session {
            message["sessionId"] = self.session.clone().into();
        }
        // Puede llevar la clave: no se registra y se borra de la memoria.
        let mut bytes = Zeroizing::new(serde_json::to_vec(&message).map_err(|_| GONE)?);
        bytes.push(0);
        self.input.write_all(&bytes).map_err(|_| GONE)?;
        let end = Instant::now() + TIMEOUT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let mut answer = self.messages.recv_timeout(left).map_err(|_| GONE)?;
            if answer["id"].as_u64() != Some(self.next) {
                continue;
            }
            if !answer["error"].is_null() {
                return Err(GONE.into());
            }
            return Ok(answer["result"].take());
        }
    }

    fn eval(&mut self, expression: &str) -> Result<Value, String> {
        let mut result = self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "returnByValue": true}),
            true,
        )?;
        if !result["exceptionDetails"].is_null() {
            return Err(GONE.into());
        }
        Ok(result["result"]["value"].take())
    }

    /// Espera a que la página termine de cargar, sin fallar si tarda.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            std::thread::sleep(Duration::from_millis(300));
            if self
                .eval("document.readyState")
                .is_ok_and(|state| state == "complete")
                || Instant::now() > end
            {
                return;
            }
        }
    }
}

pub(crate) struct Edge {
    profile: PathBuf,
    headless: bool,
    session: Option<Session>,
}

fn executable() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(r"Microsoft\Edge\Application\msedge.exe"))
        .find(|path| path.is_file())
}

impl Edge {
    /// `profile` es la carpeta del perfil propio, nunca el de la persona.
    pub(crate) fn new(profile: PathBuf, headless: bool) -> Self {
        Self {
            profile,
            headless,
            session: None,
        }
    }

    fn start(&self) -> Result<Session, String> {
        let exe = executable().ok_or("No está Microsoft Edge.")?;
        let (child_reads, input) = std::io::pipe().map_err(|_| GONE)?;
        let (output, child_writes) = std::io::pipe().map_err(|_| GONE)?;
        let (read, write) = (child_reads.as_raw_handle(), child_writes.as_raw_handle());
        // SAFETY: Son manejadores propios y abiertos; solo se marcan para que el hijo los herede.
        let inherited = unsafe {
            SetHandleInformation(read.cast(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) != 0
                && SetHandleInformation(write.cast(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) != 0
        };
        if !inherited {
            return Err(GONE.into());
        }
        let mut command = Command::new(exe);
        command
            .arg("--remote-debugging-pipe")
            .arg(format!(
                "--remote-debugging-io-pipes={},{}",
                read as usize, write as usize
            ))
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .args(["--no-first-run", "--no-default-browser-check"]);
        if self.headless {
            command.args(["--headless=new", "--disable-gpu"]);
        }
        let child = command.arg("about:blank").spawn().map_err(|_| GONE)?;
        drop((child_reads, child_writes));
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            let mut buffer = Vec::new();
            while reader.read_until(0, &mut buffer).is_ok_and(|n| n > 0) {
                if buffer.last() == Some(&0) {
                    buffer.pop();
                }
                if let Ok(message) = serde_json::from_slice(&buffer)
                    && sender.send(message).is_err()
                {
                    break;
                }
                buffer.clear();
            }
        });
        let mut session = Session {
            child,
            input,
            messages,
            next: 0,
            session: String::new(),
        };
        let end = Instant::now() + TIMEOUT;
        let target = loop {
            let targets = session.call("Target.getTargets", json!({}), false)?;
            let page = targets["targetInfos"]
                .as_array()
                .and_then(|all| all.iter().find(|t| t["type"] == "page"))
                .and_then(|t| t["targetId"].as_str().map(str::to_owned));
            match page {
                Some(id) => break id,
                None if Instant::now() < end => std::thread::sleep(Duration::from_millis(200)),
                None => return Err(GONE.into()),
            }
        };
        let attached = session.call(
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
            false,
        )?;
        session.session = attached["sessionId"].as_str().ok_or(GONE)?.to_owned();
        Ok(session)
    }

    /// Usa la sesión abierta o abre una; si falla, la próxima vez empieza de nuevo (la persona
    /// pudo cerrar la ventana).
    fn with<T>(&mut self, work: impl Fn(&mut Session) -> Result<T, String>) -> Result<T, String> {
        if let Some(session) = self.session.as_mut() {
            if session.eval("1").is_ok() {
                return work(session);
            }
            self.session = None;
        }
        let session = self.start()?;
        work(self.session.insert(session))
    }
}

/// El argumento de un script, como JSON: no puede salirse de la cadena.
fn apply(script: &str, argument: &Value) -> Zeroizing<String> {
    Zeroizing::new(format!("({script})({argument})"))
}

impl Web for Edge {
    fn goto(&mut self, url: &str) -> Result<(), String> {
        self.with(|s| {
            s.call("Page.navigate", json!({"url": url}), true)?;
            s.settle();
            Ok(())
        })
    }

    fn snapshot(&mut self) -> Result<Snapshot, String> {
        self.with(|s| {
            let value = s.eval(SNAPSHOT)?;
            serde_json::from_value(value).map_err(|_| GONE.into())
        })
    }

    fn click(&mut self, url: &str, element: u32) -> Result<bool, String> {
        self.with(|s| {
            let done = s.eval(&apply(ACT, &json!({"url": url, "n": element})))?;
            s.settle();
            Ok(done == true)
        })
    }

    fn fill(&mut self, url: &str, element: u32, text: &str) -> Result<bool, String> {
        self.with(|s| {
            let done = s.eval(&apply(
                ACT,
                &json!({"url": url, "n": element, "text": text}),
            ))?;
            Ok(done == true)
        })
    }

    fn login(&mut self, origin: &str, user: &str, password: &str) -> Result<bool, String> {
        self.with(|s| {
            let done = s.eval(&apply(
                LOGIN,
                &json!({"origin": origin, "user": user, "password": password}),
            ))?;
            s.settle();
            Ok(done == true)
        })
    }
}

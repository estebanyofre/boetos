//! Descubrir qué automatizar (ADR-0039). Apagado de fábrica: anota el programa y el título de la
//! ventana activa (y, si la persona lo enciende, los textos visibles), cifrado, por 7 días, y
//! busca repeticiones **en este equipo, sin modelo**. Nada sale de acá: una propuesta es un texto
//! que la persona ve en el chat y decide si envía.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

use crate::computer::{Screen, Window, excluded};

/// Cuánto se conserva lo observado.
const RETENTION: u64 = 7 * 24 * 3600;
/// Cada cuánto se mira la ventana activa.
pub(crate) const EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// Presupuesto de disco: a lo sumo estas anotaciones, con textos recortados.
const MAX_ENTRIES: usize = 2000;
const MAX_TITLE: usize = 200;
const MAX_TEXT: usize = 500;
/// Un hueco más largo que esto corta la secuencia.
const GAP: u64 = 600;
const MIN_TIMES: usize = 3;
const MAX_PROPOSALS: usize = 5;
const PRIVATE: &[&str] = &[
    "inprivate",
    "incognito",
    "incógnito",
    "navegación privada",
    "private browsing",
];

/// Cifra y descifra una línea del registro; `None` si no se puede.
pub(crate) type Cipher = fn(&[u8], bool) -> Option<Vec<u8>>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserveSettings {
    pub enabled: bool,
    pub paused: bool,
    /// Anotar también los textos visibles de la ventana (accesibilidad, nunca contraseñas).
    pub screen_text: bool,
    /// Programas que la persona no quiere que se anoten.
    pub excluded: Vec<String>,
    /// Propuestas descartadas para siempre.
    #[serde(default)]
    pub dismissed: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub at: u64,
    pub program: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
}

/// Una repetición detectada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub key: String,
    /// `sequence` (ventanas en orden) o `request` (el mismo pedido en los chats).
    pub kind: &'static str,
    pub steps: Vec<String>,
    pub times: u32,
    /// Momentos (segundos Unix) de las últimas veces.
    pub when: Vec<u64>,
}

struct State {
    entries: Vec<Entry>,
    loaded: bool,
}

pub(crate) struct Observer {
    settings_path: PathBuf,
    log_path: PathBuf,
    screen: Arc<dyn Screen>,
    cipher: Cipher,
    state: Mutex<State>,
}

fn clip(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() || c == '`' { ' ' } else { c })
        .take(max)
        .collect()
}

fn skipped(window: &Window, own: &[String]) -> bool {
    let title = window.title.to_lowercase();
    excluded(window)
        || own.contains(&window.program)
        || PRIVATE.iter().any(|word| title.contains(word))
}

/// Un paso de una secuencia: sin números, que suelen cambiar entre una vez y otra.
fn step(entry: &Entry) -> String {
    let mut title = String::new();
    for c in entry.title.chars() {
        let c = if c.is_ascii_digit() { '#' } else { c };
        if c != '#' || !title.ends_with('#') {
            title.push(c);
        }
    }
    format!("{} · {}", entry.program, title.trim())
}

/// Secuencias de 2 a 5 ventanas repetidas al menos [`MIN_TIMES`] veces sin solaparse. Las cortas
/// contenidas en una más larga no se repiten.
pub(crate) fn sequences(entries: &[Entry]) -> Vec<Proposal> {
    let mut sessions: Vec<Vec<(u64, String)>> = Vec::new();
    let mut last = 0;
    for entry in entries {
        let step = step(entry);
        if sessions.is_empty() || entry.at.saturating_sub(last) > GAP {
            sessions.push(Vec::new());
        }
        last = entry.at;
        if let Some(session) = sessions.last_mut()
            && session.last().is_none_or(|(_, prev)| *prev != step)
        {
            session.push((entry.at, step));
        }
    }
    let mut found: Vec<Proposal> = Vec::new();
    for length in (2..=5).rev() {
        let mut seen: BTreeMap<Vec<&str>, Vec<u64>> = BTreeMap::new();
        for session in &sessions {
            let mut free: BTreeMap<Vec<&str>, usize> = BTreeMap::new();
            for (start, window) in session.windows(length).enumerate() {
                let key: Vec<&str> = window.iter().map(|(_, s)| s.as_str()).collect();
                if free.get(&key).is_some_and(|&next| start < next) {
                    continue;
                }
                free.insert(key.clone(), start + length);
                seen.entry(key).or_default().push(window[0].0);
            }
        }
        let mut repeated: Vec<_> = seen
            .into_iter()
            .filter(|(_, w)| w.len() >= MIN_TIMES)
            .collect();
        repeated.sort_by_key(|(_, when)| std::cmp::Reverse(when.len()));
        for (steps, when) in repeated {
            let joined = steps.join(" → ");
            // Las rotaciones y los tramos de una ya elegida son la misma repetición.
            let covered = found
                .iter()
                .any(|other| steps.iter().all(|s| other.steps.iter().any(|o| o == s)));
            if !covered && found.len() < MAX_PROPOSALS {
                found.push(Proposal {
                    key: joined,
                    kind: "sequence",
                    steps: steps.iter().map(|s| (*s).to_owned()).collect(),
                    times: when.len() as u32,
                    when: when.iter().rev().take(3).copied().collect(),
                });
            }
        }
    }
    found
}

/// El mismo pedido escrito al menos [`MIN_TIMES`] veces. `requests` son `(momento, texto)`.
pub(crate) fn requests(requests: &[(u64, String)]) -> Vec<Proposal> {
    let mut seen: BTreeMap<String, (String, Vec<u64>)> = BTreeMap::new();
    for (at, text) in requests {
        let words: Vec<String> = text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()))
            .map(str::to_owned)
            .collect();
        // «sí», «dale» o «seguí» se repiten solos.
        if words.len() < 3 {
            continue;
        }
        seen.entry(words.join(" "))
            .or_insert_with(|| (clip(text, MAX_TITLE), Vec::new()))
            .1
            .push(*at);
    }
    let mut found: Vec<Proposal> = seen
        .into_iter()
        .filter(|(_, (_, when))| when.len() >= MIN_TIMES)
        .map(|(key, (text, mut when))| {
            when.sort_unstable_by(|a, b| b.cmp(a));
            Proposal {
                key: format!("chat: {key}"),
                kind: "request",
                steps: vec![text],
                times: when.len() as u32,
                when: when.into_iter().take(3).collect(),
            }
        })
        .collect();
    found.sort_by_key(|p| std::cmp::Reverse(p.times));
    found.truncate(MAX_PROPOSALS);
    found
}

impl Observer {
    /// `dir` es la carpeta de datos: ahí quedan `observe.json` y `observe.log`.
    pub(crate) fn new(dir: &Path, screen: Arc<dyn Screen>, cipher: Cipher) -> Self {
        Self {
            settings_path: dir.join("observe.json"),
            log_path: dir.join("observe.log"),
            screen,
            cipher,
            state: Mutex::new(State {
                entries: Vec::new(),
                loaded: false,
            }),
        }
    }

    pub(crate) fn settings(&self) -> ObserveSettings {
        std::fs::read(&self.settings_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save_settings(&self, settings: &ObserveSettings) -> std::io::Result<()> {
        std::fs::write(
            &self.settings_path,
            serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?,
        )
    }

    /// Si en este momento está anotando.
    pub(crate) fn watching(&self) -> bool {
        let settings = self.settings();
        settings.enabled && !settings.paused
    }

    fn load(&self, state: &mut State) {
        if state.loaded {
            return;
        }
        state.loaded = true;
        let text = std::fs::read_to_string(&self.log_path).unwrap_or_default();
        state.entries = text
            .lines()
            .filter_map(|line| {
                let bytes = decode(line)?;
                serde_json::from_slice(&(self.cipher)(&bytes, false)?).ok()
            })
            .collect();
    }

    fn line(&self, entry: &Entry) -> Option<String> {
        let bytes = serde_json::to_vec(entry).ok()?;
        Some(encode(&(self.cipher)(&bytes, true)?) + "\n")
    }

    /// Saca lo vencido y lo que pase del tope; reescribe el archivo solo si sacó algo.
    fn purge(&self, state: &mut State, now: u64) {
        let before = state.entries.len();
        state
            .entries
            .retain(|e| now.saturating_sub(e.at) < RETENTION);
        if state.entries.len() > MAX_ENTRIES {
            let extra = state.entries.len() - MAX_ENTRIES + MAX_ENTRIES / 10;
            state.entries.drain(..extra);
        }
        if state.entries.len() != before {
            let text: String = state.entries.iter().filter_map(|e| self.line(e)).collect();
            if std::fs::write(&self.log_path, text).is_err() {
                crate::log_warn!("observación: no se pudo recortar el registro");
            }
        }
    }

    /// Anota la ventana activa si cambió y no está excluida.
    pub(crate) fn sample(&self, now: u64) {
        let settings = self.settings();
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        self.load(&mut state);
        self.purge(&mut state, now);
        if !settings.enabled || settings.paused || self.screen.locked() {
            return;
        }
        let Some(window) = self.screen.foreground() else {
            return;
        };
        if skipped(&window, &settings.excluded) {
            return;
        }
        let title = clip(&window.title, MAX_TITLE);
        if state
            .entries
            .last()
            .is_some_and(|e| e.program == window.program && e.title == title)
        {
            return;
        }
        let text = if settings.screen_text {
            let elements = self.screen.elements(&window).unwrap_or_default();
            let names: Vec<&str> = elements
                .iter()
                .filter(|e| !e.password && !e.name.trim().is_empty())
                .map(|e| e.name.as_str())
                .collect();
            clip(&names.join(" | "), MAX_TEXT)
        } else {
            String::new()
        };
        let entry = Entry {
            at: now,
            program: window.program,
            title,
            text,
        };
        let written = self.line(&entry).map(|line| {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.log_path)
                .and_then(|mut file| file.write_all(line.as_bytes()))
        });
        if matches!(written, Some(Ok(()))) {
            state.entries.push(entry);
        } else {
            crate::log_warn!("observación: no se pudo anotar");
        }
    }

    /// Lo anotado y vigente, del más viejo al más nuevo.
    pub(crate) fn entries(&self, now: u64) -> Vec<Entry> {
        let Ok(mut state) = self.state.lock() else {
            return Vec::new();
        };
        self.load(&mut state);
        self.purge(&mut state, now);
        state.entries.clone()
    }

    /// Propuestas vigentes sin las descartadas. `asked` son los pedidos escritos en los chats.
    pub(crate) fn proposals(&self, now: u64, asked: &[(u64, String)]) -> Vec<Proposal> {
        let settings = self.settings();
        if !settings.enabled {
            return Vec::new();
        }
        let mut found = requests(asked);
        found.extend(sequences(&self.entries(now)));
        found.retain(|p| !settings.dismissed.contains(&p.key));
        found
    }

    pub(crate) fn dismiss(&self, key: &str) -> std::io::Result<()> {
        let mut settings = self.settings();
        settings.dismissed.insert(key.to_owned());
        self.save_settings(&settings)
    }

    /// Borra todo: lo anotado y los ajustes. Queda apagado, como nuevo.
    pub(crate) fn clear(&self) -> std::io::Result<()> {
        if let Ok(mut state) = self.state.lock() {
            state.entries.clear();
            state.loaded = true;
        }
        for path in [&self.log_path, &self.settings_path] {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

fn encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// Cifrado de Windows atado a la sesión de la persona (DPAPI). Fuera de Windows no se observa.
#[cfg(target_os = "windows")]
pub(crate) fn protect(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData},
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).ok()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: Windows solo lee `input`; `output` lo reserva él y se libera con `LocalFree`.
    unsafe {
        let done = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        };
        if done == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(bytes)
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn protect(_: &[u8], _: bool) -> Option<Vec<u8>> {
    None
}

/// Anota cada [`EVERY`] y le dice al avatar si está observando.
pub(crate) fn start(app: &tauri::AppHandle, observer: Arc<Observer>) {
    use tauri::Emitter as _;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let work = Arc::clone(&observer);
            let watching = tokio::task::spawn_blocking(move || {
                work.sample(crate::clock::unix_now());
                work.watching()
            })
            .await
            .unwrap_or(false);
            let _ = app.emit_to(
                crate::contract::AVATAR_LABEL,
                crate::contract::OBSERVING_EVENT,
                watching,
            );
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Front(Mutex<(String, String)>);

    impl Front {
        fn show(&self, program: &str, title: &str) {
            *self.0.lock().unwrap() = (program.into(), title.into());
        }
    }

    impl Screen for Front {
        fn windows(&self) -> Vec<Window> {
            Vec::new()
        }
        fn foreground(&self) -> Option<Window> {
            let (program, title) = self.0.lock().unwrap().clone();
            Some(Window {
                handle: 1,
                program,
                title,
                area: Default::default(),
            })
        }
        fn elements(&self, _: &Window) -> Result<Vec<crate::computer::Element>, String> {
            Ok(Vec::new())
        }
        fn click(&self, _: &Window, _: &[i32]) -> Result<(), String> {
            Err("no".into())
        }
        fn type_text(&self, _: &Window, _: &[i32], _: &str) -> Result<(), String> {
            Err("no".into())
        }
        fn locked(&self) -> bool {
            false
        }
        fn cursor(&self) -> (i32, i32) {
            (0, 0)
        }
        fn escape_down(&self) -> bool {
            false
        }
    }

    fn flip(data: &[u8], _: bool) -> Option<Vec<u8>> {
        Some(data.iter().map(|b| b ^ 0x5a).collect())
    }

    fn observer() -> (Observer, Arc<Front>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("boetos-observe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let front = Arc::new(Front(Mutex::default()));
        (Observer::new(&dir, front.clone(), flip), front, dir)
    }

    fn on(observer: &Observer) {
        observer
            .save_settings(&ObserveSettings {
                enabled: true,
                excluded: vec!["secreto".into()],
                ..Default::default()
            })
            .unwrap();
    }

    #[test]
    fn off_by_default_and_excluded_or_private_windows_are_never_written() {
        let (observer, front, dir) = observer();
        front.show("excel", "Gastos");
        observer.sample(100);
        assert!(observer.entries(100).is_empty());
        on(&observer);
        for (program, title) in [
            ("bitwarden", "Bóveda"),
            ("msedge", "Nueva pestaña - InPrivate"),
            ("secreto", "algo"),
            ("chrome", "Home banking"),
        ] {
            front.show(program, title);
            observer.sample(101);
        }
        assert!(observer.entries(101).is_empty());
        front.show("excel", "Gastos de mayo");
        observer.sample(102);
        observer.sample(107);
        assert_eq!(
            observer.entries(107).len(),
            1,
            "la misma ventana no se repite"
        );
        let file = std::fs::read_to_string(dir.join("observe.log")).unwrap();
        assert!(!file.contains("Gastos"), "lo guardado va cifrado: {file}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn retention_and_clear_leave_nothing() {
        let (observer, front, dir) = observer();
        on(&observer);
        front.show("excel", "uno");
        observer.sample(1_000);
        front.show("excel", "dos");
        observer.sample(1_000 + RETENTION - 10);
        assert_eq!(observer.entries(1_000 + RETENTION).len(), 1);
        observer.clear().unwrap();
        assert!(observer.entries(1_000 + RETENTION).is_empty());
        assert_eq!(observer.settings(), ObserveSettings::default());
        assert!(!dir.join("observe.log").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn entry(at: u64, program: &str, title: &str) -> Entry {
        Entry {
            at,
            program: program.into(),
            title: title.into(),
            text: String::new(),
        }
    }

    #[test]
    fn repeated_sequences_are_found_once_despite_numbers_and_noise() {
        let mut entries = Vec::new();
        for day in 0..3u64 {
            let base = day * 86_400;
            entries.push(entry(base, "outlook", &format!("Factura {day}")));
            entries.push(entry(base + 10, "excel", "Gastos"));
            entries.push(entry(base + 20, "erp", "Carga"));
            entries.push(entry(base + 30, "ruido", &"x".repeat(day as usize + 1)));
        }
        let found = sequences(&entries);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].steps,
            ["outlook · Factura #", "excel · Gastos", "erp · Carga"]
        );
        assert_eq!((found[0].times, found[0].when[0]), (3, 2 * 86_400));
        assert!(sequences(&entries[..8]).is_empty(), "dos veces no alcanza");
    }

    #[test]
    fn repeated_requests_count_and_dismissed_ones_never_come_back() {
        let (observer, _, dir) = observer();
        on(&observer);
        let asked: Vec<(u64, String)> = (1..=3)
            .map(|n| (n, format!("Armá el reporte de ventas {n}")))
            .chain((4..=8).map(|n| (n, "dale".to_owned())))
            .collect();
        let found = observer.proposals(10, &asked);
        assert_eq!(found.len(), 1);
        observer.dismiss(&found[0].key).unwrap();
        assert!(observer.proposals(10, &asked).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_encrypts_and_decrypts_a_line() {
        let sealed = protect(b"titulo privado", true).unwrap();
        assert_ne!(sealed, b"titulo privado");
        assert_eq!(protect(&sealed, false).unwrap(), b"titulo privado");
    }
}

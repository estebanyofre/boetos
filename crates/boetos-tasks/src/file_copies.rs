//! Copias de lo que el agente toca en la carpeta de un proyecto, para deshacerlo y rehacerlo
//! ([ADR-0027](../../../Docs/adr/0027-deshacer-cambios-del-agente-en-archivos.md)).
//!
//! El contenido se guarda una sola vez por su hash (`objects/`); cada conjunto de cambios es un
//! manifiesto (`sets/`). Antes de actuar se anota un diario (`pending/`) con lo que había: si la
//! app se cierra en el medio, el conjunto se completa al volver. Restaurar es idempotente, así
//! que un corte a mitad se termina repitiéndolo. Nunca se lee ni se escribe dentro de `.git`, ni
//! a través de enlaces o junctions.
//!
//! Las funciones bloquean: desde código asíncrono se llaman fuera del hilo del ejecutor.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::project_files::{SKIPPED, resolve};

/// Apertura del bloque que el anfitrión suma a la respuesta con los archivos que cambió.
pub const FILES_FENCE: &str = "```boetos-files";
/// Archivos que entran en el bloque de la respuesta; el resto se ve en el detalle.
const MAX_LISTED: usize = 50;
const MAX_DIFF_BYTES: u64 = 256 * 1024;
const MAX_DIFF_CELLS: usize = 4_000_000;

/// Cuánto se guarda y por cuánto tiempo.
#[derive(Debug, Clone, Copy)]
pub struct CopyLimits {
    /// Tope de todas las copias, en bytes.
    pub max_bytes: u64,
    /// Antigüedad máxima de un conjunto, en segundos.
    pub max_age_secs: u64,
    /// Un archivo más grande no se copia.
    pub max_file_bytes: u64,
    /// Lo más que se copia al mirar una carpeta entera antes de un comando.
    pub max_tree_bytes: u64,
    pub max_tree_files: usize,
}

impl Default for CopyLimits {
    fn default() -> Self {
        Self {
            max_bytes: 1 << 30,
            max_age_secs: 30 * 24 * 60 * 60,
            max_file_bytes: 10 << 20,
            max_tree_bytes: 200 << 20,
            max_tree_files: 20_000,
        }
    }
}

/// Lo que había en una ruta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum State {
    Absent,
    Dir,
    File {
        hash: String,
        size: u64,
        /// Permisos en Unix; 0 en Windows.
        mode: u32,
    },
    /// No se copió (demasiado grande, ilegible o no es un archivo común): solo se compara.
    Unsaved {
        size: u64,
        modified: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    before: State,
    after: State,
    /// Alguien más lo cambió entre dos cambios del agente: deshacer siempre pregunta.
    foreign: bool,
}

/// En qué punto está un conjunto. `Undoing` y `Redoing` quedan si se cortó a mitad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetState {
    Applied,
    Undoing,
    Undone,
    Redoing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Set {
    id: String,
    conversation: String,
    root: PathBuf,
    created_at: u64,
    state: SetState,
    /// Ya figura en una respuesta: los cambios siguientes van a un conjunto nuevo.
    announced: bool,
    /// Incluye comandos, que pueden tener efectos fuera de la carpeta.
    command: bool,
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    set: String,
    conversation: String,
    root: PathBuf,
    /// `None`: se miró la carpeta entera (un comando).
    paths: Option<Vec<String>>,
    before: BTreeMap<String, State>,
}

/// Un cambio anotado y todavía sin terminar; se cierra con [`FileCopies::finish`].
#[derive(Debug)]
pub struct CopyTicket {
    journal: PathBuf,
    running: Running,
}

/// Diarios de acciones que todavía corren: completar pendientes no los toca.
type Running = Arc<Mutex<BTreeSet<PathBuf>>>;

impl Drop for CopyTicket {
    /// Un cambio abandonado queda para completar más adelante.
    fn drop(&mut self) {
        if let Ok(mut running) = self.running.lock() {
            running.remove(&self.journal);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedFile {
    /// Ruta relativa a la carpeta, con `/`.
    pub path: String,
    pub change: ChangeKind,
    pub folder: bool,
    /// Sin copia: deshacer no puede recuperarlo.
    pub unsaved: bool,
}

#[derive(Debug, Clone)]
pub struct ChangeSet {
    pub id: String,
    pub conversation: String,
    pub state: SetState,
    pub command: bool,
    pub files: Vec<ChangedFile>,
}

/// Qué hacer con lo que la persona cambió después del agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnConflict {
    /// No tocar nada y devolver cuáles son.
    Ask,
    /// Dejarlos como están y restaurar el resto.
    Keep,
    Overwrite,
}

#[derive(Debug, Clone)]
pub struct Restore {
    pub set: ChangeSet,
    /// Con [`OnConflict::Ask`], si no está vacío no se cambió nada.
    pub conflicts: Vec<String>,
    /// Lo que no se pudo restaurar; el conjunto queda a medias y se puede repetir.
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyError {
    NotFound,
    Storage,
}

impl From<io::Error> for CopyError {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

type Seen = HashMap<PathBuf, (SystemTime, u64, String)>;

pub struct FileCopies {
    dir: PathBuf,
    limits: CopyLimits,
    /// Serializa las operaciones y recuerda el hash de lo ya copiado.
    seen: Mutex<Seen>,
    running: Running,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "{nanos:x}-{:x}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Escribe `bytes` en un temporal y lo pone en el lugar de `target`.
fn put_bytes(target: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let temporary = parent.join(format!(".boetos-{}.tmp", unique()));
    let written = (|| {
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&temporary, target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

fn put_json(target: &Path, value: &impl Serialize) -> io::Result<()> {
    put_bytes(target, &serde_json::to_vec(value)?, true)
}

fn get_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn listed(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn is_git(name: &str) -> bool {
    // Windows ignora los puntos y espacios del final.
    name.trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(".git")
}

/// La ruta de `relative` bajo `root`, solo si no sale de la carpeta, no es de `.git` y ningún
/// tramo existente es un enlace.
fn safe(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_owned();
    let mut missing = false;
    for part in relative.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains(['\\', ':'])
            || is_git(part)
        {
            return None;
        }
        path.push(part);
        if missing {
            continue;
        }
        match path.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => return None,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing = true,
            Err(_) => return None,
        }
    }
    Some(path)
}

fn slashed(root: &Path, path: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = path
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect();
    Some(parts?.join("/")).filter(|joined| !joined.is_empty())
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> u32 {
    0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

fn unsaved(meta: &fs::Metadata) -> State {
    let modified = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_nanos() as u64);
    State::Unsaved {
        size: meta.len(),
        modified,
    }
}

impl Set {
    fn view(&self) -> ChangeSet {
        let files = self
            .entries
            .iter()
            .map(|(path, entry)| {
                let change = match (&entry.before, &entry.after) {
                    (State::Absent, _) => ChangeKind::Created,
                    (_, State::Absent) => ChangeKind::Deleted,
                    _ => ChangeKind::Modified,
                };
                let shown = if change == ChangeKind::Deleted {
                    &entry.before
                } else {
                    &entry.after
                };
                ChangedFile {
                    path: path.clone(),
                    change,
                    folder: *shown == State::Dir,
                    unsaved: matches!(entry.before, State::Unsaved { .. }),
                }
            })
            .collect();
        ChangeSet {
            id: self.id.clone(),
            conversation: self.conversation.clone(),
            state: self.state,
            command: self.command,
            files,
        }
    }
}

impl FileCopies {
    /// Abre (o crea) las copias en `dir` y completa lo que un cierre haya dejado a medias.
    pub fn open(dir: PathBuf, limits: CopyLimits) -> io::Result<Self> {
        for part in ["objects", "sets", "pending"] {
            fs::create_dir_all(dir.join(part))?;
        }
        let copies = Self {
            dir,
            limits,
            seen: Mutex::default(),
            running: Running::default(),
        };
        copies.recover(None);
        copies.sweep(now());
        Ok(copies)
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn object(&self, hash: &str) -> PathBuf {
        self.dir.join("objects").join(hash)
    }

    fn set_path(&self, id: &str) -> PathBuf {
        self.dir.join("sets").join(format!("{id}.json"))
    }

    fn load(&self, id: &str) -> Result<Set, CopyError> {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(CopyError::NotFound);
        }
        get_json(&self.set_path(id)).ok_or(CopyError::NotFound)
    }

    fn sets(&self) -> Vec<Set> {
        listed(&self.dir.join("sets"))
            .iter()
            .filter_map(|path| get_json(path))
            .collect()
    }

    /// El estado de `path`; con `keep`, deja además la copia de su contenido. `budget` es lo que
    /// todavía se puede copiar.
    fn state(&self, seen: &mut Seen, path: &Path, keep: bool, budget: &mut u64) -> State {
        let Ok(meta) = path.symlink_metadata() else {
            return State::Absent;
        };
        if meta.is_dir() {
            return State::Dir;
        }
        if !meta.is_file() || meta.len() > self.limits.max_file_bytes || meta.len() > *budget {
            return unsaved(&meta);
        }
        *budget -= meta.len();
        let modified = meta.modified().ok();
        if let (Some(at), Some((known, size, hash))) = (modified, seen.get(path))
            && at == *known
            && meta.len() == *size
            && self.object(hash).is_file()
        {
            return State::File {
                hash: hash.clone(),
                size: *size,
                mode: mode_of(&meta),
            };
        }
        let Ok(bytes) = fs::read(path) else {
            return unsaved(&meta);
        };
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if keep {
            let object = self.object(&hash);
            if !object.is_file() && put_bytes(&object, &bytes, false).is_err() {
                return unsaved(&meta);
            }
            if let Some(at) = modified {
                seen.insert(path.to_owned(), (at, meta.len(), hash.clone()));
            }
        }
        State::File {
            hash,
            size: bytes.len() as u64,
            mode: mode_of(&meta),
        }
    }

    /// Todo lo que hay bajo `root`, salvo `.git`, las carpetas generadas y los enlaces. Los
    /// topes limitan lo que se copia, no lo que se anota: algo sin anotar parecería creado y
    /// deshacer lo borraría. Con `before` se compara contra un recorrido anterior.
    fn tree(
        &self,
        seen: &mut Seen,
        root: &Path,
        before: Option<&BTreeMap<String, State>>,
    ) -> BTreeMap<String, State> {
        let mut found = BTreeMap::new();
        let mut pending = vec![root.to_owned()];
        let mut budget = self.limits.max_tree_bytes;
        let mut files = 0;
        while let Some(folder) = pending.pop() {
            for path in listed(&folder) {
                let Some(relative) = slashed(root, &path) else {
                    continue;
                };
                let Ok(meta) = path.symlink_metadata() else {
                    continue;
                };
                let name = relative.rsplit('/').next().unwrap_or_default();
                let skipped = meta.is_dir() && SKIPPED.contains(&name);
                if meta.file_type().is_symlink() || is_git(name) || skipped {
                    continue;
                }
                if meta.is_dir() {
                    pending.push(path.clone());
                } else {
                    files += 1;
                }
                let state = match before.and_then(|all| all.get(&relative)) {
                    // Lo copiado antes se compara por contenido aunque ahora no entre.
                    Some(State::File { .. }) => {
                        let mut all = u64::MAX;
                        self.state(seen, &path, true, &mut all)
                    }
                    Some(State::Unsaved { .. }) if meta.is_file() => unsaved(&meta),
                    _ if meta.is_file() && files > self.limits.max_tree_files => unsaved(&meta),
                    _ => self.state(seen, &path, true, &mut budget),
                };
                found.insert(relative, state);
            }
        }
        found
    }

    /// El conjunto al que van los cambios de `conversation` en `root`: el último sin anunciar.
    fn open_set(&self, conversation: &str, root: &Path) -> String {
        self.sets()
            .into_iter()
            .find(|set| {
                !set.announced
                    && set.state == SetState::Applied
                    && set.conversation == conversation
                    && set.root == root
            })
            .map_or_else(|| format!("fc-{}", unique()), |set| set.id)
    }

    fn write_journal(&self, journal: &Journal) -> Result<CopyTicket, CopyError> {
        let path = self.dir.join("pending").join(format!("{}.json", unique()));
        put_json(&path, journal)?;
        if let Ok(mut running) = self.running.lock() {
            running.insert(path.clone());
        }
        Ok(CopyTicket {
            journal: path,
            running: Arc::clone(&self.running),
        })
    }

    /// Copia `path` (y anota las carpetas que todavía no existen) antes de escribirlo.
    /// `Ok(None)`: no hay nada que copiar porque la ruta no es válida o es de `.git`.
    ///
    /// # Errores
    /// `Storage` si no se pudo dejar la copia: el llamador no tiene que escribir.
    pub fn begin_file(
        &self,
        conversation: &str,
        root: &Path,
        path: &str,
    ) -> Result<Option<CopyTicket>, CopyError> {
        let (Ok(root_path), Ok(target)) = (root.canonicalize(), resolve(root, path)) else {
            return Ok(None);
        };
        let Some(relative) = slashed(&root_path, &target) else {
            return Ok(None);
        };
        if safe(&root_path, &relative).is_none() {
            return Ok(None);
        }
        let mut seen = self.lock();
        let mut paths = Vec::new();
        let mut before = BTreeMap::new();
        let parts: Vec<&str> = relative.split('/').collect();
        for end in 1..=parts.len() {
            let part = parts[..end].join("/");
            let full = root_path.join(&part);
            let mut budget = u64::MAX;
            let state = self.state(&mut seen, &full, true, &mut budget);
            if end < parts.len() && state != State::Absent {
                continue;
            }
            // Un archivo que se puede reemplazar entra en el tope; si no quedó copia, falló.
            if end == parts.len()
                && matches!(state, State::Unsaved { size, .. } if size <= self.limits.max_file_bytes)
            {
                return Err(CopyError::Storage);
            }
            paths.push(part.clone());
            before.insert(part, state);
        }
        let journal = Journal {
            set: self.open_set(conversation, &root_path),
            conversation: conversation.to_owned(),
            root: root_path,
            paths: Some(paths),
            before,
        };
        self.write_journal(&journal).map(Some)
    }

    /// Copia la carpeta antes de un comando.
    ///
    /// # Errores
    /// `Storage` si no se pudo dejar el diario: el llamador no tiene que ejecutar.
    pub fn begin_tree(&self, conversation: &str, root: &Path) -> Result<CopyTicket, CopyError> {
        let root = root.canonicalize()?;
        let mut seen = self.lock();
        let before = self.tree(&mut seen, &root, None);
        let journal = Journal {
            set: self.open_set(conversation, &root),
            conversation: conversation.to_owned(),
            root,
            paths: None,
            before,
        };
        self.write_journal(&journal)
    }

    /// Cuántos archivos de la carpeta no se copiarían antes de un comando.
    pub fn uncovered(&self, root: &Path) -> usize {
        let mut pending = vec![root.to_owned()];
        let (mut files, mut bytes, mut over) = (0, 0_u64, 0);
        while let Some(folder) = pending.pop() {
            for path in listed(&folder) {
                let Ok(meta) = path.symlink_metadata() else {
                    continue;
                };
                let name = path.file_name().and_then(|name| name.to_str());
                let name = name.unwrap_or_default();
                if meta.file_type().is_symlink() || is_git(name) {
                    continue;
                }
                if meta.is_dir() {
                    if !SKIPPED.contains(&name) {
                        pending.push(path);
                    }
                    continue;
                }
                files += 1;
                bytes = bytes.saturating_add(meta.len());
                if meta.len() > self.limits.max_file_bytes
                    || bytes > self.limits.max_tree_bytes
                    || files > self.limits.max_tree_files
                {
                    over += 1;
                }
            }
        }
        over
    }

    /// Anota cómo quedó lo que se había copiado. Devuelve cuántos archivos cambiados no tienen
    /// copia.
    pub fn finish(&self, ticket: CopyTicket) -> Result<usize, CopyError> {
        let mut seen = self.lock();
        self.close(&mut seen, &ticket.journal)
    }

    fn close(&self, seen: &mut Seen, pending: &Path) -> Result<usize, CopyError> {
        let journal: Journal = get_json(pending).ok_or(CopyError::NotFound)?;
        let command = journal.paths.is_none();
        let after = match &journal.paths {
            None => self.tree(seen, &journal.root, Some(&journal.before)),
            Some(paths) => paths
                .iter()
                .filter_map(|path| {
                    let full = safe(&journal.root, path)?;
                    let mut budget = u64::MAX;
                    Some((path.clone(), self.state(seen, &full, true, &mut budget)))
                })
                .collect(),
        };
        let mut set = self.load(&journal.set).unwrap_or_else(|_| Set {
            id: journal.set.clone(),
            conversation: journal.conversation.clone(),
            root: journal.root.clone(),
            created_at: now(),
            state: SetState::Applied,
            announced: false,
            command: false,
            entries: BTreeMap::new(),
        });
        set.command |= command;
        let paths: BTreeSet<&String> = journal.before.keys().chain(after.keys()).collect();
        let mut uncopied = 0;
        for path in paths {
            let old = journal.before.get(path).unwrap_or(&State::Absent);
            let new = after.get(path).unwrap_or(&State::Absent);
            // Lo que no se pudo recorrer no se borró.
            if old == new
                || (*new == State::Absent && safe(&journal.root, path).is_some_and(|p| p.exists()))
            {
                continue;
            }
            uncopied += usize::from(matches!(old, State::Unsaved { .. }));
            match set.entries.get_mut(path) {
                Some(entry) => {
                    entry.foreign |= entry.after != *old;
                    entry.after = new.clone();
                    if entry.before == entry.after && !entry.foreign {
                        set.entries.remove(path);
                    }
                }
                None => {
                    set.entries.insert(
                        path.clone(),
                        Entry {
                            before: old.clone(),
                            after: new.clone(),
                            foreign: false,
                        },
                    );
                }
            }
        }
        if set.entries.is_empty() {
            let _ = fs::remove_file(self.set_path(&set.id));
        } else {
            put_json(&self.set_path(&set.id), &set)?;
        }
        fs::remove_file(pending)?;
        Ok(uncopied)
    }

    /// Completa los diarios pendientes, de una conversación o de todas.
    fn recover(&self, conversation: Option<&str>) {
        let mut seen = self.lock();
        for path in listed(&self.dir.join("pending")) {
            if self.running.lock().is_ok_and(|all| all.contains(&path)) {
                continue;
            }
            let Some(journal) = get_json::<Journal>(&path) else {
                let _ = fs::remove_file(&path);
                continue;
            };
            // Sin la carpeta no se puede saber cómo quedó: se intenta otra vez más adelante.
            if conversation.is_none_or(|id| id == journal.conversation) && journal.root.is_dir() {
                let _ = self.close(&mut seen, &path);
            }
        }
    }

    /// Los bloques de los cambios de `conversation` que todavía no figuran en una respuesta.
    pub fn announce(&self, conversation: &str) -> Vec<String> {
        self.recover(Some(conversation));
        let _guard = self.lock();
        let mut sets: Vec<Set> = self
            .sets()
            .into_iter()
            .filter(|set| !set.announced && set.conversation == conversation)
            .collect();
        sets.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        sets.into_iter()
            .filter_map(|mut set| {
                set.announced = true;
                put_json(&self.set_path(&set.id), &set).ok()?;
                let view = set.view();
                let more = view.files.len().saturating_sub(MAX_LISTED);
                let block = serde_json::json!({
                    "id": view.id,
                    "command": view.command,
                    "files": view.files.iter().take(MAX_LISTED).collect::<Vec<_>>(),
                    "more": more,
                });
                // Una comilla invertida en un nombre no puede cerrar el bloque.
                let json = block.to_string().replace('`', "\\u0060");
                Some(format!("{FILES_FENCE}\n{json}\n```"))
            })
            .collect()
    }

    pub fn view(&self, id: &str) -> Result<ChangeSet, CopyError> {
        let _guard = self.lock();
        Ok(self.load(id)?.view())
    }

    /// La diferencia de un archivo de texto, con líneas `+`, `-` y de contexto; `None` si no se
    /// puede mostrar (binario, muy grande o sin copia).
    pub fn diff(&self, id: &str, path: &str) -> Result<Option<String>, CopyError> {
        let _guard = self.lock();
        let set = self.load(id)?;
        let entry = set.entries.get(path).ok_or(CopyError::NotFound)?;
        let text = |state: &State| match state {
            State::Absent => Some(String::new()),
            State::File { hash, size, .. } if *size <= MAX_DIFF_BYTES => {
                String::from_utf8(fs::read(self.object(hash)).ok()?).ok()
            }
            _ => None,
        };
        Ok(text(&entry.before)
            .zip(text(&entry.after))
            .map(|(before, after)| line_diff(&before, &after)))
    }

    /// Deshace (o, con `redo`, rehace) un conjunto.
    ///
    /// # Errores
    /// `NotFound` si ya no está; `Storage` si no se pudo anotar o la carpeta ya no existe.
    pub fn restore(&self, id: &str, redo: bool, on: OnConflict) -> Result<Restore, CopyError> {
        let mut seen = self.lock();
        let mut set = self.load(id)?;
        if !set.root.is_dir() {
            return Err(CopyError::Storage);
        }
        let mut wanted = BTreeMap::new();
        let mut conflicts = Vec::new();
        let mut failed = Vec::new();
        for (path, entry) in &set.entries {
            let (desired, expected) = if redo {
                (&entry.after, &entry.before)
            } else {
                (&entry.before, &entry.after)
            };
            let Some(full) = safe(&set.root, path) else {
                failed.push(path.clone());
                continue;
            };
            let mut budget = u64::MAX;
            let current = self.state(&mut seen, &full, false, &mut budget);
            if current == *desired {
                continue;
            }
            let usable = match desired {
                State::Unsaved { .. } => false,
                State::File { hash, .. } => self.object(hash).is_file(),
                _ => true,
            };
            if !usable {
                failed.push(path.clone());
                continue;
            }
            if current != *expected || (!redo && entry.foreign) {
                conflicts.push(path.clone());
                if on == OnConflict::Keep {
                    continue;
                }
            }
            wanted.insert(path.clone(), desired.clone());
        }
        if on == OnConflict::Ask && !conflicts.is_empty() {
            return Ok(Restore {
                set: set.view(),
                conflicts,
                failed: Vec::new(),
            });
        }
        // Lo que nunca se pudo copiar no vuelve por más que se repita.
        let hopeless = failed.len();
        set.state = if redo {
            SetState::Redoing
        } else {
            SetState::Undoing
        };
        put_json(&self.set_path(&set.id), &set)?;
        self.apply(&set.root, &wanted, &mut failed);
        if failed.len() == hopeless {
            set.state = if redo {
                SetState::Applied
            } else {
                SetState::Undone
            };
            put_json(&self.set_path(&set.id), &set)?;
        }
        Ok(Restore {
            set: set.view(),
            conflicts,
            failed,
        })
    }

    /// Deja cada ruta como pide `wanted`: primero quita (de lo más hondo hacia arriba) y
    /// después crea. Una carpeta con cosas que no son del conjunto se deja.
    fn apply(&self, root: &Path, wanted: &BTreeMap<String, State>, failed: &mut Vec<String>) {
        for (path, state) in wanted.iter().rev() {
            let Some(full) = safe(root, path) else {
                continue;
            };
            let Ok(meta) = full.symlink_metadata() else {
                continue;
            };
            let removed = match state {
                State::Absent | State::Dir if !meta.is_dir() => {
                    (*state == State::Absent || meta.is_file()).then(|| fs::remove_file(&full))
                }
                State::Absent if meta.is_dir() && !listed(&full).is_empty() => None,
                State::Absent | State::File { .. } if meta.is_dir() => Some(fs::remove_dir(&full)),
                _ => None,
            };
            if removed.is_some_and(|result| result.is_err()) {
                failed.push(path.clone());
            }
        }
        for (path, state) in wanted {
            let done = match (state, safe(root, path)) {
                (State::Absent, _) => continue,
                (_, None) => Err(io::ErrorKind::PermissionDenied.into()),
                (State::Dir, Some(full)) => fs::create_dir_all(full),
                (State::File { hash, mode, .. }, Some(full)) => fs::read(self.object(hash))
                    .and_then(|bytes| {
                        if let Some(parent) = full.parent() {
                            fs::create_dir_all(parent)?;
                        }
                        put_bytes(&full, &bytes, true)?;
                        set_mode(&full, *mode)
                    }),
                (State::Unsaved { .. }, _) => continue,
            };
            if done.is_err() && !failed.contains(path) {
                failed.push(path.clone());
            }
        }
    }

    /// Borra las copias de una conversación eliminada.
    pub fn forget(&self, conversation: &str) {
        {
            let _guard = self.lock();
            for set in self.sets() {
                if set.conversation == conversation {
                    let _ = fs::remove_file(self.set_path(&set.id));
                }
            }
            for path in listed(&self.dir.join("pending")) {
                if get_json::<Journal>(&path).is_some_and(|j| j.conversation == conversation) {
                    let _ = fs::remove_file(path);
                }
            }
        }
        self.sweep(now());
    }

    /// Aplica los topes: borra lo vencido, después los conjuntos más viejos hasta entrar en el
    /// espacio, y las copias que ya nadie usa.
    pub fn sweep(&self, at: u64) {
        self.clean(at, false);
    }

    /// Los topes, conservando mientras entren las copias sueltas: evitan releer la carpeta.
    pub fn trim(&self, at: u64) {
        self.clean(at, true);
    }

    fn clean(&self, at: u64, keep_spare: bool) {
        let mut seen = self.lock();
        let mut sets = self.sets();
        sets.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
        let mut kept = BTreeSet::new();
        let mut total = 0;
        let mut keep = |state: &State, total: &mut u64| {
            if let State::File { hash, size, .. } = state
                && kept.insert(hash.clone())
            {
                *total += size;
            }
        };
        for path in listed(&self.dir.join("pending")) {
            let age = fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok());
            // El de una carpeta que ya no vuelve no queda para siempre.
            if age.is_some_and(|age| at.saturating_sub(age.as_secs()) > self.limits.max_age_secs) {
                let _ = fs::remove_file(&path);
                continue;
            }
            let journal = get_json::<Journal>(&path);
            for state in journal.iter().flat_map(|j| j.before.values()) {
                keep(state, &mut total);
            }
        }
        let mut full = false;
        for set in sets {
            let old = at.saturating_sub(set.created_at) > self.limits.max_age_secs;
            let size: u64 = set
                .entries
                .values()
                .flat_map(|entry| [&entry.before, &entry.after])
                .map(|state| match state {
                    State::File { size, .. } => *size,
                    _ => 0,
                })
                .sum();
            full |= total + size > self.limits.max_bytes;
            if old || full {
                let _ = fs::remove_file(self.set_path(&set.id));
                continue;
            }
            for entry in set.entries.values() {
                keep(&entry.before, &mut total);
                keep(&entry.after, &mut total);
            }
        }
        let mut spare = Vec::new();
        for path in listed(&self.dir.join("objects")) {
            let name = path.file_name().and_then(|name| name.to_str());
            if name.is_some_and(|name| kept.contains(name)) {
                continue;
            }
            spare.push((fs::metadata(&path).map_or(0, |meta| meta.len()), path));
        }
        for (size, path) in spare {
            total += size;
            if !keep_spare || total > self.limits.max_bytes {
                let _ = fs::remove_file(path);
            }
        }
        seen.retain(|_, (_, _, hash)| self.object(hash).is_file());
    }
}

/// Diferencia por líneas con tres de contexto; `⋯` separa los tramos.
fn line_diff(before: &str, after: &str) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut lines: Vec<(char, &str)> = old[..head].iter().map(|line| (' ', *line)).collect();
    if a.len().saturating_mul(b.len()) > MAX_DIFF_CELLS {
        lines.extend(a.iter().map(|line| ('-', *line)));
        lines.extend(b.iter().map(|line| ('+', *line)));
    } else {
        // Subsecuencia común más larga, de atrás hacia adelante.
        let width = b.len() + 1;
        let mut common = vec![0_u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                common[i * width + j] = if a[i] == b[j] {
                    common[(i + 1) * width + j + 1] + 1
                } else {
                    common[(i + 1) * width + j].max(common[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                lines.push((' ', a[i]));
                i += 1;
                j += 1;
            } else if i < a.len()
                && (j == b.len() || common[(i + 1) * width + j] >= common[i * width + j + 1])
            {
                lines.push(('-', a[i]));
                i += 1;
            } else {
                lines.push(('+', b[j]));
                j += 1;
            }
        }
    }
    lines.extend(old[old.len() - tail..].iter().map(|line| (' ', *line)));
    let near = |at: usize| {
        lines[at.saturating_sub(3)..lines.len().min(at + 4)]
            .iter()
            .any(|(mark, _)| *mark != ' ')
    };
    let mut out = String::new();
    let mut gap = false;
    for (at, (mark, line)) in lines.iter().enumerate() {
        if near(at) {
            if gap && !out.is_empty() {
                out.push_str("⋯\n");
            }
            gap = false;
            out.push(*mark);
            out.push_str(line);
            out.push('\n');
        } else {
            gap = true;
        }
    }
    out
}

#[cfg(test)]
mod tests;

//! Windows: AppContainer estable por servidor y job sin escape, ambos desde CreateProcess.
//!
//! El servidor solo ve su carpeta propia, su propio archivo, los programas que lo ejecutan (solo
//! lectura) y las carpetas que la persona permitió. Internet es una capacidad aparte; `localhost`
//! queda siempre cerrado. Cualquier fallo al armar el contenedor impide el arranque.
use super::{Channel, McpServerDefinition, folders};
use crate::{SandboxFolder, find_program};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, c_void},
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Mutex,
};
use tokio::io::BufReader;
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE,
        HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation,
    },
    Security::{
        Authorization::*,
        Isolation::{
            CreateAppContainerProfile, DeleteAppContainerProfile,
            DeriveAppContainerSidFromAppContainerName,
        },
        *,
    },
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*},
};

/// Leer y ejecutar (`FILE_GENERIC_READ | FILE_GENERIC_EXECUTE`).
const READ: u32 = 0x0012_00A9;
/// Leer, ejecutar, escribir y borrar, sin cambiar permisos ni dueño.
const MODIFY: u32 = 0x0013_01BF;
/// Capacidad propia: abre los programas compartidos (Node, uv, Python) a los contenedores de Boetos.
const RUNTIME: &str = "boetos.mcpRuntime";
/// Capacidad de Windows para conectarse a internet, sin aceptar conexiones ni ver la red local.
const INTERNET: &str = "S-1-15-3-1";
/// Procesos vivos a la vez dentro de un servidor: `npx` y `uvx` abren varios.
const MAX_PROCESSES: u32 = 32;
/// Lo que Boetos pone para los servidores, en la carpeta común. Solo lo pueden leer: en la propia
/// podrían cambiar un archivo por un enlace y hacer que Boetos escriba en otro lado.
const SHIM: &str = "_realpath.cjs";
/// Lo que se precarga en Node. Ver el comentario del archivo.
const REALPATH: &str = include_str!("realpath.cjs");

/// Termina el árbol incluso si el servidor cerró stdio, se canceló o cayó el consumidor.
pub(super) struct Job {
    handle: OwnedHandle,
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: el handle permanece abierto durante la llamada; al salir se
        // cierra también con KILL_ON_JOB_CLOSE aunque esta terminación falle.
        unsafe {
            TerminateJobObject(self.handle.as_raw_handle(), 1);
        }
    }
}

/// Convierte un BOOL Win32 de inmediato, antes de perder GetLastError.
fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Codifica rutas y datos Win32 terminados en NUL; rechaza truncamiento.
fn wide(text: impl AsRef<OsStr>) -> io::Result<Vec<u16>> {
    let mut units: Vec<_> = text.as_ref().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    units.push(0);
    Ok(units)
}

/// Escapa una palabra para el parser CRT, sin intérprete de comandos.
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        let count = if ch == '"' { 2 * slashes + 1 } else { slashes };
        out.extend(std::iter::repeat_n('\\', count));
        out.push(ch);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', 2 * slashes));
    out.push('"');
    out
}

/// Reserva un pipe anónimo; solo el extremo del hijo puede heredarse.
fn pipe(child_reads: bool) -> io::Result<(OwnedHandle, File)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: CreatePipe inicializa ambos handles independientes al tener éxito.
    let (read, write) = unsafe {
        check(CreatePipe(&mut read, &mut write, null(), 0))?;
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    };
    let (child, parent) = if child_reads {
        (read, write)
    } else {
        (write, read)
    };
    // SAFETY: el extremo del hijo sigue bajo propiedad exclusiva de esta función.
    unsafe {
        check(SetHandleInformation(
            child.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        ))?
    }
    Ok((child, parent.into()))
}

/// Quién libera la memoria del SID.
enum Owner {
    FreeSid,
    LocalFree,
}

struct Sid(PSID, Owner);
impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: cada constructor anota la función que la API pide para liberar ese puntero.
        unsafe {
            match self.1 {
                Owner::FreeSid => {
                    FreeSid(self.0);
                }
                Owner::LocalFree => {
                    LocalFree(self.0);
                }
            }
        }
    }
}

/// Nombre del contenedor de un servidor. El id viene del catálogo y forma parte de una ruta:
/// solo se admiten letras, números y guiones.
fn container(item: &str) -> io::Result<Vec<u16>> {
    if item.is_empty()
        || item.len() > 40
        || !item.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(io::Error::other("identificador de servidor inválido"));
    }
    wide(format!("Boetos.Mcp.{item}"))
}

/// El SID del servidor, el mismo en cada sesión. No crea nada en el equipo.
fn derived(item: &str) -> io::Result<Sid> {
    let name = container(item)?;
    let mut sid = null_mut();
    // SAFETY: nombre terminado en NUL y salida válida durante la llamada.
    let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
    if hr < 0 || sid.is_null() {
        return Err(io::Error::other("no se pudo crear el SID aislado"));
    }
    Ok(Sid(sid, Owner::FreeSid))
}

/// Registra el contenedor del servidor si todavía no existe y devuelve su SID.
fn identity(item: &str) -> io::Result<Sid> {
    let name = container(item)?;
    let mut sid = null_mut();
    // SAFETY: nombre terminado en NUL y salida válida durante la llamada.
    let hr = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            name.as_ptr(),
            name.as_ptr(),
            null(),
            0,
            &mut sid,
        )
    };
    if hr >= 0 && !sid.is_null() {
        return Ok(Sid(sid, Owner::FreeSid));
    }
    // HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)
    if hr as u32 == 0x8007_00B7 {
        return derived(item);
    }
    Err(io::Error::other("no se pudo crear el contenedor aislado"))
}

/// SID de una capacidad definida por Boetos a partir de su nombre.
fn capability(name: &str) -> io::Result<Sid> {
    let name = wide(name)?;
    let (mut groups, mut sids) = (null_mut(), null_mut());
    let (mut group_count, mut count) = (0, 0);
    // SAFETY: la API entrega dos arreglos de LocalAlloc con SID también de LocalAlloc. Se conserva
    // el primero de la segunda lista y se libera el resto.
    unsafe {
        check(DeriveCapabilitySidsFromName(
            name.as_ptr(),
            &mut groups,
            &mut group_count,
            &mut sids,
            &mut count,
        ))?;
        for index in 0..group_count as usize {
            LocalFree(*groups.add(index));
        }
        LocalFree(groups.cast());
        let first = if count == 0 { null_mut() } else { *sids };
        for index in 1..count as usize {
            LocalFree(*sids.add(index));
        }
        LocalFree(sids.cast());
        if first.is_null() {
            return Err(io::Error::other("no se pudo crear la capacidad"));
        }
        Ok(Sid(first, Owner::LocalFree))
    }
}

/// SID a partir de su forma de texto.
fn parse_sid(text: &str) -> io::Result<Sid> {
    let text = wide(text)?;
    let mut sid = null_mut();
    // SAFETY: texto terminado en NUL; la salida es de LocalAlloc.
    unsafe { check(ConvertStringSidToSidW(text.as_ptr(), &mut sid))? };
    Ok(Sid(sid, Owner::LocalFree))
}

/// Un cambio de permisos lee, modifica y escribe la lista entera: dos a la vez perderían uno.
static ACL: Mutex<()> = Mutex::new(());

/// `true` si la lista ya tiene una entrada propia de `sid` con exactamente `mask`.
///
/// # Safety
/// `acl` debe ser nulo o una lista válida, y `sid` un SID válido.
unsafe fn has_entry(
    acl: *const windows_sys::Win32::Security::ACL,
    sid: PSID,
    mask: Option<u32>,
) -> bool {
    if acl.is_null() {
        return false;
    }
    // SAFETY: GetAce valida el índice, y una entrada ACCESS_ALLOWED lleva el SID en SidStart.
    unsafe {
        (0..u32::from((*acl).AceCount)).any(|index| {
            let mut raw = null_mut();
            if GetAce(acl, index, &mut raw) == 0 {
                return false;
            }
            let ace = raw.cast::<ACCESS_ALLOWED_ACE>();
            (*ace).Header.AceType == 0
                && u32::from((*ace).Header.AceFlags) & INHERITED_ACE == 0
                && mask.is_none_or(|mask| (*ace).Mask == mask)
                && EqualSid((&raw const (*ace).SidStart).cast_mut().cast(), sid) != 0
        })
    }
}

/// Deja a `sid` con exactamente `mask` sobre `path`, o sin nada si es `None`. Con `deep`
/// alcanza también a lo que contenga; sin él, una carpeta solo se puede listar. No toca las entradas de nadie más. La primera vez, Windows recorre toda la carpeta. Retirar lo que nunca se dio no es un error: darlo tampoco habría podido ser.
fn set_access(path: &Path, sid: &Sid, mask: Option<u32>, deep: bool) -> io::Result<()> {
    let _guard = ACL.lock().map_err(|_| io::ErrorKind::Other)?;
    let inherit = deep && path.is_dir();
    let name = wide(path)?;
    let failed = |code: u32| io::Error::from_raw_os_error(code as i32);
    // SAFETY: `old` apunta dentro de `descriptor`, que vive hasta el final; `new` es de LocalAlloc.
    unsafe {
        let (mut old, mut descriptor) = (null_mut(), null_mut());
        let code = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut descriptor,
        );
        if code == ERROR_ACCESS_DENIED && mask.is_none() {
            // Retirar: si no se puede ni leer el permiso, tampoco se pudo dar. No hay nada nuestro.
            return Ok(());
        }
        if code != 0 {
            return Err(failed(code));
        }
        // Retirar una entrada que no está no es un cambio; dar un permiso que ya está, tampoco.
        let skip = match mask {
            Some(mask) => has_entry(old, sid.0, Some(mask)),
            None => !has_entry(old, sid.0, None),
        };
        let code = if skip {
            0
        } else {
            let entry = EXPLICIT_ACCESS_W {
                grfAccessPermissions: mask.unwrap_or(0),
                grfAccessMode: if mask.is_some() {
                    SET_ACCESS
                } else {
                    REVOKE_ACCESS
                },
                grfInheritance: if inherit {
                    SUB_CONTAINERS_AND_OBJECTS_INHERIT
                } else {
                    NO_INHERITANCE
                },
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    ptstrName: sid.0.cast(),
                    ..Default::default()
                },
            };
            let mut new = null_mut();
            match SetEntriesInAclW(1, &entry, old, &mut new) {
                0 => {
                    let code = SetNamedSecurityInfoW(
                        name.as_ptr(),
                        SE_FILE_OBJECT,
                        DACL_SECURITY_INFORMATION,
                        null_mut(),
                        null_mut(),
                        new,
                        null(),
                    );
                    LocalFree(new.cast());
                    code
                }
                code => code,
            }
        };
        LocalFree(descriptor);
        if code == 0 { Ok(()) } else { Err(failed(code)) }
    }
}

/// Un permiso que no se pudo retirar porque su archivo o carpeta ya no existe.
fn gone(error: &io::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
        .map(|code| Some(code as i32))
        .contains(&error.raw_os_error())
}

/// Abre para `item` sus carpetas permitidas. Repetirlo no cambia nada: solo escribe cuando falta
/// la entrada o cambió el permiso.
pub(super) fn grant(item: &str, folders: &[SandboxFolder]) -> io::Result<()> {
    let sid = derived(item)?;
    for folder in folders {
        let mask = if folder.write { MODIFY } else { READ };
        set_access(Path::new(&folder.path), &sid, Some(mask), true)?;
    }
    Ok(())
}

/// Retira a `item` el permiso sobre `paths`. Una carpeta que ya no existe no es un error.
pub(super) fn release(item: &str, paths: &[SandboxFolder]) -> io::Result<()> {
    let sid = derived(item)?;
    for folder in paths {
        match set_access(Path::new(&folder.path), &sid, None, true) {
            Err(e) if gone(&e) => {}
            other => other?,
        }
    }
    Ok(())
}

/// Retira a `item` el permiso sobre su archivo propio ([`entry`]), si la definición tiene uno.
pub(super) fn release_entry(item: &str, server: &McpServerDefinition) -> io::Result<()> {
    let Some(path) = entry(server)? else {
        return Ok(());
    };
    let sid = derived(item)?;
    match set_access(&path, &sid, None, false) {
        Err(e) if gone(&e) => Ok(()),
        other => other,
    }
}

/// Borra el contenedor de `item`: sin él, ningún proceso puede volver a usar esa identidad.
pub(super) fn forget(item: &str) {
    if let Ok(name) = container(item) {
        // SAFETY: nombre terminado en NUL; borrar uno inexistente no hace nada.
        unsafe {
            DeleteAppContainerProfile(name.as_ptr());
        }
    }
}

/// Lo que hay que ejecutar dentro del contenedor.
#[derive(Debug, Default, PartialEq, Eq)]
struct Program {
    exe: PathBuf,
    args: Vec<String>,
    /// Programas compartidos que tiene que poder leer.
    runtime: Vec<PathBuf>,
    /// Carpetas que van primero en su `PATH`.
    path: Vec<PathBuf>,
    /// Es Node: necesita [`REALPATH`].
    node: bool,
    /// Archivo propio del servidor: el ejecutable suelto o el script `.cmd` que la persona eligió.
    /// Se abre solo ese archivo, nunca su carpeta.
    entry: Option<PathBuf>,
}

/// Nombre del programa, sin carpeta ni extensión y en minúsculas.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Si es un script de comandos, que Windows corre con `cmd.exe`.
fn is_script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Comando y argumentos de la definición, sin la envoltura de `cmd.exe /d /c` que el anfitrión pone
/// alrededor de los `.cmd`.
fn unwrapped(server: &McpServerDefinition) -> (PathBuf, Vec<String>) {
    let mut exe = PathBuf::from(&server.command);
    let mut args = server.args.clone();
    if stem(&exe) == "cmd" && args.len() >= 3 && args[0] == "/d" && args[1] == "/c" {
        exe = PathBuf::from(&args[2]);
        args.drain(..3);
    }
    (exe, args)
}

/// El archivo que la definición da como programa cuando no es un lanzador conocido. `None` para
/// los lanzadores, que ya traen lo suyo.
///
/// # Errors
/// Si el archivo no existe.
fn entry(server: &McpServerDefinition) -> io::Result<Option<PathBuf>> {
    let (exe, _) = unwrapped(server);
    let near = |exe: &Path| exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = stem(&exe);
    let launcher = matches!(name.as_str(), "npx" | "npm" | "node" | "uv" | "uvx")
        || (matches!(name.as_str(), "python" | "python3")
            && near(&exe).join("Lib").join("os.py").is_file());
    if launcher {
        return Ok(None);
    }
    folders::canonical(&exe).map(Some)
}

/// El `node.exe` real. Los gestores de versiones ponen un intermediario en el `PATH` que adentro
/// del contenedor no funcionaría; se le pregunta a él, y solo al del `PATH` de la persona: correr
/// fuera del contenedor una ruta que vino en la definición sería una forma de escapar.
fn host_node() -> io::Result<PathBuf> {
    use std::os::windows::process::CommandExt;
    let found = find_program("node").ok_or_else(|| io::Error::other("no se encontró Node"))?;
    let out = std::process::Command::new(found)
        .args(["-p", "process.execPath"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() {
        // Un intermediario puede negarse (p. ej. si su gestor ya no confía en esa instalación).
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(io::Error::other(format!(
            "el Node del PATH no respondió cuál es el real{}",
            if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            }
        )));
    }
    let path = PathBuf::from(text);
    if path.is_absolute() && path.is_file() {
        folders::canonical(&path)
    } else {
        Err(io::Error::other("no se encontró Node"))
    }
}

/// El Node real que corresponde a `exe`. Un gestor de versiones puede poner en el `PATH` un
/// lanzador que adentro del contenedor no llega al Node verdadero, así que si `exe` es el Node
/// del `PATH` de la persona (el mismo archivo, aunque la ruta se escriba distinto) se le pregunta
/// a él; cualquier otro `node.exe` se usa tal cual.
fn real_node(exe: &Path) -> io::Result<PathBuf> {
    let on_path = match find_program("node") {
        Some(found) => folders::canonical(&found)? == folders::canonical(exe)?,
        None => false,
    };
    if on_path {
        host_node()
    } else {
        folders::canonical(exe)
    }
}

/// Traduce la definición a un programa que funcione aislado: `npx` pasa a ser Node con su script
/// (sin `cmd.exe`), un `.cmd` va con `cmd.exe` y de Node, uv y Python se abre solo lo que necesitan.
fn program(server: &McpServerDefinition) -> io::Result<Program> {
    let (exe, mut args) = unwrapped(server);
    let name = stem(&exe);
    let near = |exe: &Path| exe.parent().map(Path::to_path_buf).unwrap_or_default();
    match name.as_str() {
        "npx" | "npm" => {
            let script = format!("node_modules/npm/bin/{name}-cli.js");
            let beside = near(&exe);
            let candidate = beside.join("node.exe");
            let node = if candidate.is_file() && beside.join(&script).is_file() {
                real_node(&candidate)?
            } else {
                host_node()?
            };
            let home = near(&node);
            let script = home.join(script);
            if !script.is_file() {
                return Err(io::Error::other("no se encontró npm junto a Node"));
            }
            args.insert(0, script.to_string_lossy().into_owned());
            Ok(Program {
                runtime: vec![node.clone(), home.join("node_modules").join("npm")],
                path: vec![home],
                exe: node,
                args,
                node: true,
                ..Default::default()
            })
        }
        "node" => {
            let node = real_node(&exe)?;
            Ok(Program {
                runtime: vec![node.clone()],
                path: vec![near(&node)],
                exe: node,
                args,
                node: true,
                ..Default::default()
            })
        }
        "uv" | "uvx" => {
            let exe = folders::canonical(&exe)?;
            let home = near(&exe);
            Ok(Program {
                runtime: ["uv.exe", "uvx.exe"]
                    .map(|file| home.join(file))
                    .into_iter()
                    .filter(|file| file.is_file())
                    .collect(),
                path: vec![home],
                exe,
                args,
                ..Default::default()
            })
        }
        // Una instalación completa de Python: necesita su biblioteca, que está al lado.
        "python" | "python3" if near(&exe).join("Lib").join("os.py").is_file() => {
            let exe = folders::canonical(&exe)?;
            let home = near(&exe);
            Ok(Program {
                runtime: vec![home.clone()],
                path: vec![home],
                exe,
                args,
                ..Default::default()
            })
        }
        _ => {
            let exe = folders::canonical(&exe)?;
            if !is_script(&exe) {
                return Ok(Program {
                    exe: exe.clone(),
                    args,
                    entry: Some(exe),
                    ..Default::default()
                });
            }
            // `cmd.exe` viene con Windows: un contenedor ya lo puede leer.
            let shell = std::env::var_os("ComSpec").map_or_else(
                || PathBuf::from(r"C:\Windows\System32\cmd.exe"),
                PathBuf::from,
            );
            let shell = folders::canonical(&shell)?;
            args.insert(0, exe.to_string_lossy().into_owned());
            args.insert(0, "/c".into());
            args.insert(0, "/d".into());
            Ok(Program {
                exe: shell,
                args,
                entry: Some(exe),
                ..Default::default()
            })
        }
    }
}

/// Entorno del servidor: carpetas de usuario dentro de `home`, lo mínimo del sistema y lo que
/// pide su definición. Nada más de lo que tiene Boetos. `shim` es [`REALPATH`], ya escrito y abierto.
fn environment(
    server: &McpServerDefinition,
    program: &Program,
    home: &Path,
    shim: &Path,
) -> io::Result<Vec<u16>> {
    let mut vars: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut set = |name: &str, value: String| {
        vars.insert(name.to_uppercase(), (name.to_owned(), value));
    };
    for name in [
        "SystemRoot",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "LANG",
    ] {
        if let Ok(value) = std::env::var(name) {
            set(name, value);
        }
    }
    for (name, folder) in [
        ("USERPROFILE", ""),
        ("HOME", ""),
        ("APPDATA", "Roaming"),
        ("LOCALAPPDATA", "Local"),
        ("TEMP", "Temp"),
        ("TMP", "Temp"),
        ("npm_config_cache", "npm"),
        ("UV_CACHE_DIR", "uv"),
        ("UV_PYTHON_INSTALL_DIR", "python"),
    ] {
        let path = if folder.is_empty() {
            home.to_path_buf()
        } else {
            home.join(folder)
        };
        fs::create_dir_all(&path)?;
        set(name, path.to_string_lossy().into_owned());
    }
    // Windows cambia `TEMP` por esta carpeta al crear un proceso en un contenedor, y no la crea.
    let temp = format!("Local/Packages/Boetos.Mcp.{}/AC/Temp", server.item);
    fs::create_dir_all(home.join(temp))?;
    set("npm_config_update_notifier", "false".into());
    // Del PATH de la persona quedan los programas del sistema (por ejemplo, Git), que el
    // contenedor ya puede leer; el resto no lo podría abrir.
    let host = std::env::var_os("PATH").unwrap_or_default();
    let path = program
        .path
        .iter()
        .cloned()
        .chain(std::env::split_paths(&host).filter(|dir| folders::is_system(dir)));
    let path = std::env::join_paths(path).map_err(io::Error::other)?;
    set("PATH", path.to_string_lossy().into_owned());
    let own = server.env.iter().chain(&server.secrets);
    for (name, value) in own.clone() {
        set(name, value.clone());
    }
    if program.node {
        let shim = shim.to_string_lossy().replace('\\', "/");
        let theirs = own
            .filter(|(name, _)| name.eq_ignore_ascii_case("NODE_OPTIONS"))
            .map(|(_, value)| format!(" {value}"))
            .collect::<String>();
        set(
            "NODE_OPTIONS",
            format!("--preserve-symlinks --preserve-symlinks-main --require \"{shim}\"{theirs}"),
        );
    }
    let mut block = Vec::new();
    for (name, value) in vars.values() {
        block.extend(wide(format!("{name}={value}"))?);
    }
    block.push(0);
    Ok(block)
}

/// Construye un job privado con tope de procesos, sin permiso de escape.
fn job_handle() -> io::Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = MAX_PROCESSES;
    // SAFETY: el job anónimo no es heredable y se posee hasta el cierre de la guarda.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        check(SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ))?;
        Ok(handle)
    }
}

/// Memoria alineada de STARTUPINFOEX; se destruye antes de liberar sus valores prestados.
struct Attributes(Vec<usize>);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: solo se construye después de inicialización satisfactoria.
        unsafe {
            DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast());
        }
    }
}

/// Reserva la lista con tres atributos vivos hasta que se cree el proceso.
fn attributes() -> io::Result<Attributes> {
    let mut bytes = 0;
    // SAFETY: primera consulta de tamaño, segunda con capacidad suficiente y alineada.
    unsafe {
        InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        check(InitializeProcThreadAttributeList(
            buf.as_mut_ptr().cast(),
            3,
            0,
            &mut bytes,
        ))?;
        Ok(Attributes(buf))
    }
}

/// Comprueba el contenedor, sus capacidades exactas y la pertenencia al job antes de reanudar.
fn verify(
    process: HANDLE,
    job: &Job,
    sid: &Sid,
    capabilities: &[SID_AND_ATTRIBUTES],
) -> io::Result<()> {
    let mut member = 0;
    let mut token = null_mut();
    // SAFETY: process pertenece al hijo suspendido y las salidas son DWORD.
    unsafe {
        check(IsProcessInJob(
            process,
            job.handle.as_raw_handle(),
            &mut member,
        ))?;
        if member == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut flag = 0u32;
        let mut len = 0;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&mut flag as *mut u32).cast(),
            4,
            &mut len,
        ))?;
        if len != 4 || flag != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut buffer = [0usize; 128];
        let bytes = size_of_val(&buffer) as u32;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenAppContainerSid,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut len,
        ))?;
        let actual = (*buffer.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer;
        if actual.is_null() || EqualSid(actual, sid.0) == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenCapabilities,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut len,
        ))?;
        let groups = buffer.as_ptr().cast::<TOKEN_GROUPS>();
        let first = (&raw const (*groups).Groups).cast::<SID_AND_ATTRIBUTES>();
        let exact = (*groups).GroupCount as usize == capabilities.len()
            && (0..capabilities.len()).all(|index| {
                let found = (*first.add(index)).Sid;
                capabilities.iter().any(|c| EqualSid(c.Sid, found) != 0)
            });
        if !exact {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

/// Arranca `server` aislado. `root` es la carpeta de datos de los servidores; la propia es
/// `root\<id>` y conserva sus cachés entre sesiones. Cualquier fallo cierra el job.
pub(super) fn launch(
    root: &Path,
    server: &McpServerDefinition,
    cancel: &CancellationToken,
) -> io::Result<(Channel, Job)> {
    let sandbox = server.sandbox.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
    let program = program(server)?;
    let root = folders::canonical(root)?;
    let data = root.parent().unwrap_or(&root);
    // Primero se comprueba todo lo que pueda fallar sin tocar el equipo: si el aislamiento no se
    // puede aplicar, no queda ni contenedor ni permiso a medias.
    let allowed: Vec<(PathBuf, u32)> = sandbox
        .folders
        .iter()
        .map(|folder| {
            let path =
                folders::allowed_folder(Path::new(&folder.path), data).map_err(io::Error::other)?;
            // Si la ruta ahora lleva a otro lado, no es la carpeta que aprobó la persona.
            if path != Path::new(&folder.path) {
                return Err(io::Error::other("una carpeta permitida cambió de lugar"));
            }
            Ok((path, if folder.write { MODIFY } else { READ }))
        })
        .collect::<io::Result<_>>()?;
    let sid = identity(&server.item)?;
    let runtime = capability(RUNTIME)?;
    let internet = parse_sid(INTERNET)?;
    let home = root.join(&server.item);
    fs::create_dir_all(&home)?;
    set_access(&home, &sid, Some(MODIFY), true)?;
    let shim = root.join(SHIM);
    if program.node {
        if !fs::read(&shim).is_ok_and(|text| text == REALPATH.as_bytes()) {
            fs::write(&shim, REALPATH)?;
        }
        set_access(&shim, &runtime, Some(READ), false)?;
    }
    // `cmd` encuentra un programa del PATH listando la carpeta: sin eso, el `.cmd` que instala npm
    // no llega a `node`. Lo demás que haya ahí sigue cerrado.
    let listed = program
        .path
        .iter()
        .filter(|dir| !program.runtime.contains(dir));
    let opened = program.runtime.iter().map(|path| (path, true));
    for (path, deep) in opened
        .chain(listed.map(|dir| (dir, false)))
        .filter(|(path, _)| !folders::is_system(path))
    {
        match set_access(path, &runtime, Some(READ), deep) {
            // Una instalación de otra cuenta: si el contenedor no la puede leer, no arranca.
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {}
            other => other?,
        }
    }
    for (path, mask) in &allowed {
        set_access(path, &sid, Some(*mask), true)?;
    }
    if let Some(entry) = &program.entry {
        set_access(entry, &sid, Some(READ), false)?;
    }
    let job = Job {
        handle: job_handle()?,
    };
    let (stdin, input) = pipe(true)?;
    let (stdout, output) = pipe(false)?;
    // Lo abre Boetos: desde adentro no siempre se puede. Un pipe sin lector cortaría al servidor.
    let stderr = File::options().write(true).open("NUL")?;
    // SAFETY: el handle es propio y sigue abierto hasta después de crear el proceso.
    unsafe {
        check(SetHandleInformation(
            stderr.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        ))?
    }
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let jobs = [job.handle.as_raw_handle()];
    let mut granted: Vec<_> = std::iter::once(&runtime)
        .chain(sandbox.network.then_some(&internet))
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.0,
            Attributes: 4, // SE_GROUP_ENABLED
        })
        .collect();
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        Capabilities: granted.as_mut_ptr(),
        CapabilityCount: granted.len() as u32,
        Reserved: 0,
    };
    let mut attrs = attributes()?;
    let list = attrs.0.as_mut_ptr().cast();
    let mut info = STARTUPINFOEXW::default();
    info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    info.StartupInfo.hStdInput = handles[0];
    info.StartupInfo.hStdOutput = handles[1];
    info.StartupInfo.hStdError = handles[2];
    info.lpAttributeList = list;
    let mut pi = PROCESS_INFORMATION::default();
    let env = environment(server, &program, &home, &shim)?;
    let mut line = wide(
        std::iter::once(quote(&program.exe.to_string_lossy()))
            .chain(program.args.iter().map(|arg| quote(arg)))
            .collect::<Vec<_>>()
            .join(" "),
    )?;
    let binary = wide(&program.exe)?;
    let cwd = wide(&home)?;
    // SAFETY: cada valor apuntado vive hasta después de CreateProcessW. Solo
    // los dos extremos stdio cruzan al hijo. La lista incluye el job al nacer.
    unsafe {
        for (kind, value, size) in [
            (
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&capabilities as *const SECURITY_CAPABILITIES).cast::<c_void>(),
                size_of_val(&capabilities),
            ),
            (
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.as_ptr().cast(),
                size_of_val(&handles),
            ),
            (
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                jobs.as_ptr().cast(),
                size_of_val(&jobs),
            ),
        ] {
            check(UpdateProcThreadAttribute(
                list,
                0,
                kind as usize,
                value,
                size,
                null_mut(),
                null(),
            ))
            .map_err(|e| io::Error::other(format!("atributo {kind}: {e}")))?;
        }
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        check(CreateProcessW(
            binary.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW
                | CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &info.StartupInfo,
            &mut pi,
        ))
        .map_err(|e| io::Error::other(format!("CreateProcessW: {e}")))?;
        let process = OwnedHandle::from_raw_handle(pi.hProcess);
        let thread = OwnedHandle::from_raw_handle(pi.hThread);
        verify(process.as_raw_handle(), &job, &sid, &granted)
            .map_err(|e| io::Error::other(format!("token: {e}")))?;
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if ResumeThread(thread.as_raw_handle()) != 1 {
            return Err(io::Error::other("inicio suspendido inválido"));
        }
    }
    Ok((
        Channel {
            hidden: Default::default(),
            modern: false,
            probe: std::time::Duration::from_secs(10),
            info: Default::default(),
            input: Box::new(tokio::fs::File::from_std(input)),
            output: BufReader::new(Box::new(tokio::fs::File::from_std(output))),
        },
        job,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(command: &Path, args: &[&str]) -> McpServerDefinition {
        McpServerDefinition {
            command: command.to_string_lossy().into_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn npx_runs_node_directly_and_only_opens_what_it_needs() {
        let dir = tempfile::tempdir().unwrap();
        let home = folders::canonical(dir.path()).unwrap();
        let bin = home.join("node_modules/npm/bin");
        fs::create_dir_all(&bin).unwrap();
        for file in [
            home.join("node.exe"),
            home.join("npx.cmd"),
            bin.join("npx-cli.js"),
        ] {
            fs::write(file, "").unwrap();
        }
        let npx = home.join("npx.cmd");
        let wrapped = definition(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &["/d", "/c", &npx.to_string_lossy(), "-y", "paquete"],
        );
        let found = program(&wrapped).unwrap();
        assert_eq!(found.exe, home.join("node.exe"));
        assert!(found.args[0].ends_with("npx-cli.js"));
        assert_eq!(found.args[1..], ["-y", "paquete"]);
        assert_eq!(
            found.runtime,
            [home.join("node.exe"), home.join("node_modules").join("npm")],
            "los demás paquetes globales no se abren"
        );
        assert!(found.node && found.entry.is_none());
    }

    #[test]
    fn a_loose_program_runs_in_place_and_only_its_own_file_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let exe = folders::canonical(dir.path()).unwrap().join("server.exe");
        fs::write(&exe, "").unwrap();
        let found = program(&definition(&exe, &["a"])).unwrap();
        assert_eq!(
            found,
            Program {
                exe: exe.clone(),
                args: vec!["a".into()],
                entry: Some(exe.clone()),
                ..Default::default()
            }
        );
        // Un python.exe suelto tampoco abre la carpeta donde está.
        let python = exe.with_file_name("python.exe");
        fs::write(&python, "").unwrap();
        let loose = definition(&python, &[]);
        assert_eq!(program(&loose).unwrap().entry, Some(python.clone()));
        assert_eq!(entry(&loose).unwrap(), Some(python));
        // Un .cmd va con cmd.exe y se abre solo el script.
        let script = exe.with_file_name("server.cmd");
        fs::write(&script, "").unwrap();
        let wrapped = definition(
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &["/d", "/c", &script.to_string_lossy(), "-y"],
        );
        let found = program(&wrapped).unwrap();
        assert!(stem(&found.exe) == "cmd");
        assert_eq!(found.args[1..], ["/c", &script.to_string_lossy(), "-y"]);
        assert_eq!((found.entry, found.runtime), (Some(script), Vec::new()));
    }

    #[test]
    fn only_a_program_that_is_not_a_launcher_has_an_entry_file() {
        let dir = tempfile::tempdir().unwrap();
        // La carpeta temporal puede venir con nombre corto (`RUNNER~1`) y se compara la ruta real.
        let root = crate::mcp::folders::canonical(dir.path()).unwrap();
        let wrap = |path: &Path| {
            definition(
                Path::new(r"C:\Windows\System32\cmd.exe"),
                &["/d", "/c", &path.to_string_lossy()],
            )
        };
        for name in ["npx.cmd", "uvx.exe", "node.exe"] {
            let path = root.join(name);
            fs::write(&path, "").unwrap();
            // Un lanzador se reconoce por su nombre, suelto o envuelto.
            assert_eq!(entry(&definition(&path, &[])).unwrap(), None, "{name}");
            assert_eq!(entry(&wrap(&path)).unwrap(), None, "{name}");
        }
        // Un python.exe sin su biblioteca al lado no es una instalación: es un ejecutable suelto.
        let loose = root.join("python.exe");
        fs::write(&loose, "").unwrap();
        assert_eq!(entry(&definition(&loose, &[])).unwrap(), Some(loose));
        let script = root.join("server.cmd");
        fs::write(&script, "").unwrap();
        assert_eq!(entry(&wrap(&script)).unwrap(), Some(script));
        // Si el archivo propio no existe, no hay nada que abrir ni que retirar.
        assert!(entry(&definition(&root.join("falta.exe"), &[])).is_err());
    }

    #[test]
    fn an_id_that_could_leave_its_folder_is_refused() {
        for bad in ["", "..", "a/b", r"a\b", "a b", &"x".repeat(41)] {
            assert!(container(bad).is_err(), "{bad}");
        }
        assert!(container("3f1c2a10-0000-4000-8000-000000000000").is_ok());
    }
}

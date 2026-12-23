//! Windows: LPAC sin capacidades y job sin breakaway, ambos desde CreateProcess.
//! Se comparte solo una copia del binario. Ningún argumento concede acceso a rutas.
use super::{Channel, McpServerDefinition};
use std::{
    ffi::{OsStr, c_void},
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use tokio::io::BufReader;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        *,
    },
    Storage::FileSystem::{CreateDirectoryW, GetDriveTypeW},
    System::{JobObjects::*, Pipes::CreatePipe, Threading::*, WindowsProgramming::DRIVE_FIXED},
};

/// Termina el árbol incluso si el servidor cerró stdio, se canceló o cayó el consumidor.
pub(super) struct Job {
    handle: OwnedHandle,
    directory: PathBuf,
    _profile: Profile,
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: el handle permanece abierto durante la llamada; al salir se
        // cierra también con KILL_ON_JOB_CLOSE aunque esta terminación falle.
        unsafe {
            TerminateJobObject(self.handle.as_raw_handle(), 1);
        }
        let _ = fs::remove_dir_all(&self.directory);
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

struct Profile(Vec<u16>);
impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: solo se guarda el nombre único de un perfil creado por esta sesión.
        unsafe {
            DeleteAppContainerProfile(self.0.as_ptr());
        }
    }
}
struct Sid(PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: CreateAppContainerProfile devuelve un SID propio para FreeSid.
        unsafe {
            FreeSid(self.0);
        }
    }
}

/// Crea una identidad efímera sin perfil persistente ni exenciones de loopback.
fn identity() -> io::Result<(Sid, Profile)> {
    let name = wide(format!("Boetos.Mcp.{}", Uuid::new_v4().simple()))?;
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
    if hr < 0 || sid.is_null() {
        return Err(io::Error::other("no se pudo crear el SID aislado"));
    }
    Ok((Sid(sid), Profile(name)))
}

/// Crea el directorio con DACL protegida desde el primer instante. El propietario
/// gestiona la copia; solo este SID aislado recibe lectura y ejecución heredables.
fn create_directory(path: &Path, sid: &Sid) -> io::Result<()> {
    let path = wide(path)?;
    let mut text = null_mut();
    // SAFETY: la API entrega una cadena UTF-16 terminada en NUL de LocalAlloc.
    let id = unsafe {
        check(ConvertSidToStringSidW(sid.0, &mut text))?;
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1
        }
        let id = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        id
    };
    let sddl = wide(format!(
        "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;{id})"
    ))?;
    let mut descriptor = null_mut();
    // SAFETY: el descriptor vive hasta que CreateDirectoryW copia los atributos.
    unsafe {
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = check(CreateDirectoryW(path.as_ptr(), &attributes));
        LocalFree(descriptor);
        result
    }
}

/// Construye un job privado con tope de procesos, sin permiso de escape.
fn job_handle() -> io::Result<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 8;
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

/// Marca la lista con cuatro atributos vivos hasta que se cree el proceso.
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

/// Comprueba el token y pertenencia al job antes de reanudar el hilo inicial.
fn verify(process: HANDLE, job: &Job, sid: &Sid) -> io::Result<()> {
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
        if (*buffer.as_ptr().cast::<TOKEN_GROUPS>()).GroupCount != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

/// Solo admite ejecutables locales independientes. El host no resuelve rutas
/// recibidas como argumentos ni copia dependencias. Cualquier fallo cierra el job.
pub(super) fn launch(
    root: &Path,
    server: &McpServerDefinition,
    cancel: &CancellationToken,
) -> io::Result<(Channel, Job)> {
    let source = Path::new(&server.command);
    let drive = server
        .command
        .get(..3)
        .filter(|s| s.as_bytes()[0].is_ascii_alphabetic() && s.ends_with(":\\"))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let drive = wide(drive)?;
    // SAFETY: raíz de volumen local terminada en NUL.
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != DRIVE_FIXED
        || !source
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (sid, profile) = identity()?;
    let handle = job_handle()?;
    let directory = root.join(Uuid::new_v4().to_string());
    create_directory(&directory, &sid)?;
    let job = Job {
        handle,
        directory,
        _profile: profile,
    };
    let binary = job.directory.join("server.exe");
    {
        let mut file = File::open(source)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        io::copy(&mut file, &mut File::create_new(&binary)?)?;
    }
    let (stdin, input) = pipe(true)?;
    let (stdout, output) = pipe(false)?;
    let (stderr, _diagnostic) = pipe(false)?;
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let jobs = [job.handle.as_raw_handle()];
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        ..Default::default()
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
    let mut line = wide(
        std::iter::once(quote(&binary.to_string_lossy()))
            .chain(server.args.iter().map(|arg| quote(arg)))
            .collect::<Vec<_>>()
            .join(" "),
    )?;
    let binary = wide(binary)?;
    let cwd = wide(&job.directory)?;
    let mut env = Vec::new();
    for key in [
        "APPDATA",
        "LOCALAPPDATA",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERPROFILE",
    ] {
        env.extend(wide(format!(
            "{key}={}",
            std::env::var(key).map_err(io::Error::other)?
        ))?);
    }
    env.push(0);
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
        verify(process.as_raw_handle(), &job, &sid)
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

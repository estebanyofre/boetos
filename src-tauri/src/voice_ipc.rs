//! Voz del panel: reconocimiento y síntesis con motores intercambiables.
//!
//! El host solo conoce las puertas de `boetos-voice`; qué motor se usa lo dice
//! la configuración (`voice.json` en la carpeta de datos, sin secretos). Las
//! claves viven en el almacén del SO bajo `voice-<motor>` y nunca vuelven a la
//! UI. Los motores del sistema (hoy la síntesis nativa) se registran aquí.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use boetos_voice::{
    AudioClip, CancellationToken, Credential, EngineInfo, EngineSettings, FASTER_WHISPER,
    LOCAL_WHISPER, Speech, SttRequest, TtsRequest, VoiceError, VoiceRegistry,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    contract::{
        PANEL_LABEL, VoiceConfig, VoiceConfigView, VoiceEngineView, VoiceSideConfig, VoiceSpeech,
    },
    credential_ipc::DesktopCredentials,
    credentials::CredentialStore,
};

type Reply<T> = Result<T, &'static str>;

const MAX_FIELD: usize = 200;
const MAX_URL: usize = 2048;
/// Tope del audio que acepta el comando (en base64, ~25 MiB de audio).
const MAX_AUDIO_B64: usize = 34 * 1024 * 1024;

/// Estado del módulo.
pub struct VoiceService {
    file: PathBuf,
    registry: VoiceRegistry,
    credentials: Arc<CredentialStore>,
    config: Mutex<VoiceConfig>,
    /// Motor de síntesis en uso, para poder cortarlo.
    speaking: Mutex<Option<(CancellationToken, Arc<dyn boetos_voice::TextToSpeech>)>>,
    /// Servidor de whisper.cpp lanzado por la app, si se usa el motor local.
    local: tokio::sync::Mutex<Option<LocalServer>>,
}

/// `whisper-server` en marcha en esta máquina. Se mata al soltarlo.
struct LocalServer {
    /// Programa y modelo con los que se lanzó: si cambian, se relanza.
    key: (String, String, bool),
    port: u16,
    child: std::process::Child,
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Cuánto se espera a que el servidor local cargue el modelo y acepte conexiones.
const LOCAL_READY_SECS: u64 = 90;
/// faster-whisper puede descargar el modelo la primera vez: se le da más margen.
const FASTER_READY_SECS: u64 = 900;
/// Servidor de faster-whisper que se copia a la carpeta de datos al lanzarlo.
const FASTER_SCRIPT: &str = include_str!("../resources/faster_whisper_server.py");

/// Lanza `whisper-server` en un puerto libre de loopback y espera a que responda.
///
/// # Errores
/// `invalid_configuration` si el programa o el modelo no existen, `unavailable`
/// si no arranca o no responde a tiempo.
async fn start_local(
    executable: String,
    model: String,
    script: Option<PathBuf>,
) -> Reply<LocalServer> {
    use std::{
        net::{Ipv4Addr, TcpListener, TcpStream},
        path::Path,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let fast = script.is_some();
    // whisper.cpp necesita programa y modelo en disco; faster-whisper usa `python` del
    // PATH por defecto y un nombre de modelo (se descarga solo la primera vez).
    let (executable, model) = if fast {
        (
            if executable.is_empty() {
                "python".to_owned()
            } else {
                executable
            },
            if model.is_empty() {
                "base".to_owned()
            } else {
                model
            },
        )
    } else {
        (executable, model)
    };
    if !fast && (!Path::new(&executable).is_file() || !Path::new(&model).is_file()) {
        return Err("invalid_configuration");
    }
    if fast && (model.len() > 200 || model.chars().any(|c| c.is_control() || c == '"')) {
        return Err("invalid_configuration");
    }
    tauri::async_runtime::spawn_blocking(move || {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|l| l.local_addr())
            .map_err(|_| "unavailable")?
            .port();
        let mut command = Command::new(&executable);
        if let Some(script) = &script {
            command.args([
                &script.to_string_lossy(),
                "--model",
                &model,
                "--port",
                &port.to_string(),
            ]);
        } else {
            command.args([
                "-m",
                &model,
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
            ]);
        }
        command
            .current_dir(
                script
                    .as_deref()
                    .and_then(Path::parent)
                    .or_else(|| Path::new(&executable).parent())
                    .unwrap_or_else(|| Path::new(".")),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn().map_err(|error| {
            log_warn!("whisper local: no se pudo lanzar: {error}");
            "unavailable"
        })?;
        let deadline = Instant::now()
            + Duration::from_secs(if fast {
                FASTER_READY_SECS
            } else {
                LOCAL_READY_SECS
            });
        loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                log_warn!("whisper local: el servidor terminó antes de estar listo");
                return Err("unavailable");
            }
            if TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, port).into(),
                Duration::from_millis(200),
            )
            .is_ok()
            {
                log_info!("whisper local: servidor listo en el puerto {port}");
                return Ok(LocalServer {
                    key: (executable, model, fast),
                    port,
                    child,
                });
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("provider_timeout");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
    .await
    .map_err(|_| "unavailable")?
}

fn default_config() -> VoiceConfig {
    let side = |engine: &str| VoiceSideConfig {
        engine: engine.into(),
        model: String::new(),
        voice: String::new(),
        base_url: String::new(),
        executable: String::new(),
    };
    VoiceConfig {
        language: crate::host_text::language().into(),
        stt: side("openai"),
        tts: side(if cfg!(any(target_os = "windows", target_os = "macos")) {
            "system"
        } else {
            "openai"
        }),
        speak_replies: false,
    }
}

/// Registro con los motores de nube y los del sistema que esta plataforma ofrezca.
fn registry() -> VoiceRegistry {
    #[allow(unused_mut)]
    let mut registry = VoiceRegistry::with_defaults();
    #[cfg(target_os = "windows")]
    registry.register_stt(
        EngineInfo {
            id: "system",
            label: "Sistema (Windows)",
            needs_credential: false,
            default_model: "",
            default_voice: "",
        },
        system_stt::factory,
    );
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    registry.register_tts(
        EngineInfo {
            id: "system",
            label: "Sistema",
            needs_credential: false,
            default_model: "",
            default_voice: "",
        },
        system::factory,
    );
    registry
}

/// Registra el servicio. Debe ir después de las credenciales.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let file = crate::data_dir::resolve(app)?.join("voice.json");
    let config = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(default_config);
    app.manage(VoiceService {
        file,
        registry: registry(),
        credentials: app.state::<DesktopCredentials>().store(),
        config: Mutex::new(config),
        speaking: Mutex::default(),
        local: tokio::sync::Mutex::default(),
    });
    Ok(())
}

/// Segunda barrera además de la capability.
fn panel(window: &WebviewWindow) -> Reply<()> {
    if window.label() == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

fn failure(error: VoiceError) -> &'static str {
    error.code()
}

fn engine_view(info: EngineInfo) -> VoiceEngineView {
    VoiceEngineView {
        id: info.id.into(),
        label: info.label.into(),
        needs_credential: info.needs_credential,
        default_model: info.default_model.into(),
        default_voice: info.default_voice.into(),
    }
}

fn credential_ref(engine: &str) -> String {
    format!("voice-{engine}")
}

impl VoiceService {
    /// Lee la clave de un motor desde el almacén del SO (bloqueante, va en un hilo aparte).
    async fn credential(&self, engine: &str) -> Reply<Option<Credential>> {
        let store = Arc::clone(&self.credentials);
        let reference = credential_ref(engine);
        tauri::async_runtime::spawn_blocking(move || {
            store
                .get(&reference)
                .map(|s| s.map(|s| Credential::ApiKey(s.expose().to_owned())))
        })
        .await
        .map_err(|_| "unavailable")?
        .map_err(|_| "unavailable")
    }

    /// Ajustes para crear el motor. La clave es para la dirección oficial: con otra, escrita a
    /// mano en `voice.json`, no se envía.
    async fn settings(&self, side: &VoiceSideConfig) -> Reply<EngineSettings> {
        let base_url = Some(side.base_url.clone()).filter(|u| !u.trim().is_empty());
        Ok(EngineSettings {
            model: side.model.clone(),
            voice: side.voice.clone(),
            credential: match base_url {
                None => self.credential(&side.engine).await?,
                Some(_) => None,
            },
            base_url,
        })
    }

    /// Si el agente lee en voz alta sus respuestas.
    pub(crate) fn speak_replies(&self) -> bool {
        self.current().is_ok_and(|config| config.speak_replies)
    }

    /// Enciende o apaga la lectura de respuestas y lo guarda en `voice.json`.
    pub(crate) fn set_speak_replies(&self, on: bool) -> Reply<()> {
        let mut config = self.current()?;
        config.speak_replies = on;
        let text = serde_json::to_string_pretty(&config).map_err(|_| "storage")?;
        std::fs::write(&self.file, text).map_err(|_| "storage")?;
        *self.config.lock().map_err(|_| "unavailable")? = config;
        Ok(())
    }

    fn current(&self) -> Reply<VoiceConfig> {
        self.config
            .lock()
            .map(|c| c.clone())
            .map_err(|_| "unavailable")
    }

    async fn view(&self) -> Reply<VoiceConfigView> {
        let mut saved = Vec::new();
        let engines: HashSet<_> = self
            .registry
            .stt_engines()
            .into_iter()
            .chain(self.registry.tts_engines())
            .map(|e| e.id)
            .collect();
        for id in engines {
            if self.credential(id).await?.is_some() {
                saved.push(id.to_owned());
            }
        }
        saved.sort();
        Ok(VoiceConfigView {
            config: self.current()?,
            stt_engines: self
                .registry
                .stt_engines()
                .into_iter()
                .map(engine_view)
                .collect(),
            tts_engines: self
                .registry
                .tts_engines()
                .into_iter()
                .map(engine_view)
                .collect(),
            credentials: saved,
        })
    }

    /// Valida y guarda la configuración; `secret` reemplaza la clave de `engine`.
    async fn set(
        &self,
        config: VoiceConfig,
        engine: Option<String>,
        secret: Option<String>,
    ) -> Reply<VoiceConfigView> {
        let known = |id: &str, tts: bool| {
            let list = if tts {
                self.registry.tts_engines()
            } else {
                self.registry.stt_engines()
            };
            list.iter().any(|e| e.id == id)
        };
        let side_ok = |s: &VoiceSideConfig| {
            s.model.chars().count() <= MAX_FIELD
                && s.voice.chars().count() <= MAX_FIELD
                && s.base_url.chars().count() <= MAX_URL
        };
        if !known(&config.stt.engine, false)
            || !known(&config.tts.engine, true)
            || !side_ok(&config.stt)
            || !side_ok(&config.tts)
            || !matches!(config.language.as_str(), "es" | "en")
        {
            return Err("invalid_configuration");
        }
        if let (Some(engine), Some(secret)) = (engine, secret.filter(|s| !s.trim().is_empty())) {
            if !known(&engine, false) && !known(&engine, true) {
                return Err("invalid_configuration");
            }
            let store = Arc::clone(&self.credentials);
            let reference = credential_ref(&engine);
            let secret = zeroize::Zeroizing::new(secret);
            tauri::async_runtime::spawn_blocking(move || store.set(&reference, &secret))
                .await
                .map_err(|_| "unavailable")?
                .map_err(|_| "invalid_secret")?;
        }
        let text = serde_json::to_string_pretty(&config).map_err(|_| "storage")?;
        std::fs::write(&self.file, text).map_err(|_| "storage")?;
        *self.config.lock().map_err(|_| "unavailable")? = config;
        self.view().await
    }

    /// Borra la clave guardada de un motor.
    async fn forget(&self, engine: String) -> Reply<VoiceConfigView> {
        let store = Arc::clone(&self.credentials);
        let reference = credential_ref(&engine);
        tauri::async_runtime::spawn_blocking(move || store.delete(&reference))
            .await
            .map_err(|_| "unavailable")?
            .map_err(|_| "unavailable")?;
        self.view().await
    }

    /// URL del servidor local de whisper.cpp, lanzándolo (o relanzándolo si
    /// cambió su configuración o murió) cuando hace falta.
    async fn local_url(&self, side: &VoiceSideConfig) -> Reply<String> {
        let fast = side.engine == FASTER_WHISPER;
        let key = (
            side.executable.trim().to_owned(),
            side.model.trim().to_owned(),
            fast,
        );
        let script = if fast {
            Some(self.write_faster_script()?)
        } else {
            None
        };
        let mut slot = self.local.lock().await;
        let alive = slot
            .as_mut()
            .is_some_and(|s| s.key == key && matches!(s.child.try_wait(), Ok(None)));
        if !alive {
            *slot = None;
            *slot = Some(start_local(key.0, key.1, script).await?);
        }
        let port = slot.as_ref().map_or(0, |s| s.port);
        Ok(format!("http://127.0.0.1:{port}"))
    }

    /// Deja el servidor de faster-whisper en la carpeta de datos (siempre la versión de esta app).
    fn write_faster_script(&self) -> Reply<PathBuf> {
        let dir = self.file.parent().ok_or("unavailable")?.join("voice");
        std::fs::create_dir_all(&dir).map_err(|_| "unavailable")?;
        let path = dir.join("faster_whisper_server.py");
        std::fs::write(&path, FASTER_SCRIPT).map_err(|_| "unavailable")?;
        Ok(path)
    }

    /// Detiene el servidor local, si hay uno. Se llama al cerrar la app.
    pub async fn shutdown(&self) {
        *self.local.lock().await = None;
    }

    async fn transcribe(&self, clip: AudioClip) -> Reply<String> {
        let config = self.current()?;
        let mut settings = self.settings(&config.stt).await?;
        if config.stt.engine == LOCAL_WHISPER || config.stt.engine == FASTER_WHISPER {
            settings.base_url = Some(self.local_url(&config.stt).await?);
        }
        let engine = self
            .registry
            .build_stt(&config.stt.engine, &settings)
            .map_err(failure)?;
        let out = engine
            .transcribe(
                SttRequest {
                    clip,
                    language: Some(config.language),
                },
                &CancellationToken::new(),
            )
            .await
            .map_err(failure)?;
        Ok(out.text)
    }

    async fn speak(&self, text: String) -> Reply<VoiceSpeech> {
        let config = self.current()?;
        let engine = self
            .registry
            .build_tts(&config.tts.engine, &self.settings(&config.tts).await?)
            .map_err(failure)?;
        let cancel = CancellationToken::new();
        if let Ok(mut slot) = self.speaking.lock()
            && let Some((previous, old)) = slot.replace((cancel.clone(), Arc::clone(&engine)))
        {
            previous.cancel();
            old.stop();
        }
        let request = TtsRequest {
            text,
            voice: Some(config.tts.voice).filter(|v| !v.is_empty()),
            language: Some(config.language),
        };
        match engine.speak(request, &cancel).await.map_err(failure)? {
            Speech::Audio(clip) => Ok(VoiceSpeech::Audio {
                mime: clip.mime,
                data: STANDARD.encode(clip.bytes),
            }),
            Speech::SpokenNatively => Ok(VoiceSpeech::Native),
        }
    }

    /// Si la voz del sistema sigue hablando; `None` si el motor no lo sabe o no hay ninguno.
    fn is_speaking(&self) -> Option<bool> {
        let engine = self
            .speaking
            .lock()
            .ok()?
            .as_ref()
            .map(|(_, engine)| Arc::clone(engine))?;
        engine.speaking()
    }

    /// Corta lo que se esté diciendo o sintetizando.
    fn stop(&self) {
        if let Ok(mut slot) = self.speaking.lock()
            && let Some((cancel, engine)) = slot.take()
        {
            cancel.cancel();
            engine.stop();
        }
    }
}

/// Devuelve la configuración, los motores disponibles y qué claves hay guardadas.
#[tauri::command]
pub async fn voice_get_config(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
) -> Reply<VoiceConfigView> {
    panel(&window)?;
    service.view().await
}

/// Guarda la configuración; `secret` (si no está vacío) reemplaza la clave de `engine`.
#[tauri::command]
pub async fn voice_set_config(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
    config: VoiceConfig,
    engine: Option<String>,
    secret: Option<String>,
) -> Reply<VoiceConfigView> {
    panel(&window)?;
    service.set(config, engine, secret).await
}

/// Borra la clave guardada de un motor.
#[tauri::command]
pub async fn voice_delete_credential(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
    engine: String,
) -> Reply<VoiceConfigView> {
    panel(&window)?;
    service.forget(engine).await
}

/// Transcribe una grabación (`data` en base64) con el motor configurado.
#[tauri::command]
pub async fn voice_transcribe(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
    mime: String,
    data: String,
) -> Reply<String> {
    panel(&window)?;
    if data.len() > MAX_AUDIO_B64 {
        return Err("invalid_input");
    }
    let bytes = STANDARD.decode(data).map_err(|_| "invalid_input")?;
    service.transcribe(AudioClip { mime, bytes }).await
}

/// Sintetiza `text` con el motor configurado y corta lo que sonara antes.
#[tauri::command]
pub async fn voice_speak(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
    text: String,
) -> Reply<VoiceSpeech> {
    panel(&window)?;
    service.speak(text).await
}

/// Dice si la voz del sistema sigue hablando, para que la escucha activa no la dicte.
/// `None`: el motor en uso no lo sabe y el panel lo estima.
#[tauri::command]
pub async fn voice_speaking(
    window: WebviewWindow,
    service: State<'_, VoiceService>,
) -> Reply<Option<bool>> {
    panel(&window)?;
    Ok(service.is_speaking())
}

/// Corta la voz en curso (voz interrumpible).
#[tauri::command]
pub async fn voice_stop(window: WebviewWindow, service: State<'_, VoiceService>) -> Reply<()> {
    panel(&window)?;
    service.stop();
    Ok(())
}

/// Síntesis nativa del sistema operativo (WinRT en Windows, AVSpeech en macOS).
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod system {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use boetos_voice::{
        CancellationToken, EngineSettings, Speech, TextToSpeech, TtsRequest, VoiceError,
    };

    struct SystemTts(Mutex<tts::Tts>);

    /// Fábrica del motor del sistema; falla si el SO no expone síntesis.
    pub(super) fn factory(_: &EngineSettings) -> Result<Arc<dyn TextToSpeech>, VoiceError> {
        let tts = tts::Tts::default().map_err(|e| {
            log_warn!("voz del sistema no disponible: {e}");
            VoiceError::Unsupported
        })?;
        Ok(Arc::new(SystemTts(Mutex::new(tts))))
    }

    #[async_trait]
    impl TextToSpeech for SystemTts {
        async fn speak(
            &self,
            request: TtsRequest,
            _: &CancellationToken,
        ) -> Result<Speech, VoiceError> {
            if request.text.trim().is_empty() {
                return Err(VoiceError::InvalidInput);
            }
            let mut tts = self.0.lock().map_err(|_| VoiceError::Unavailable)?;
            tts.speak(request.text, true).map_err(|e| {
                log_warn!("voz del sistema: {e}");
                VoiceError::Unavailable
            })?;
            Ok(Speech::SpokenNatively)
        }

        fn stop(&self) {
            if let Ok(mut tts) = self.0.lock() {
                let _ = tts.stop();
            }
        }

        fn speaking(&self) -> Option<bool> {
            self.0.lock().ok()?.is_speaking().ok()
        }
    }
}

/// Reconocimiento nativo de Windows (SAPI) sin red: corre un guion de PowerShell 5.1 con el WAV.
#[cfg(target_os = "windows")]
mod system_stt {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::Arc,
        time::{Duration, Instant},
    };

    use async_trait::async_trait;
    use boetos_voice::{
        CancellationToken, EngineSettings, SpeechToText, SttRequest, Transcript, VoiceError,
    };

    /// Guion que reconoce el WAV; se copia a la carpeta temporal al usarlo.
    const SCRIPT: &str = include_str!("../resources/system_stt.ps1");
    /// Tiempo máximo de una transcripción.
    const MAX_SECS: u64 = 60;
    /// Código de salida del guion cuando no hay reconocedor para el idioma.
    const NO_RECOGNIZER: i32 = 3;

    struct SystemStt;

    /// Fábrica del motor del sistema.
    pub(super) fn factory(_: &EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError> {
        Ok(Arc::new(SystemStt))
    }

    /// Idioma de dos letras apto para pasarlo como argumento; vacío si no es válido.
    pub(super) fn language_arg(language: Option<&str>) -> String {
        language
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| l.len() == 2 && l.chars().all(|c| c.is_ascii_lowercase()))
            .unwrap_or_default()
    }

    #[async_trait]
    impl SpeechToText for SystemStt {
        async fn transcribe(
            &self,
            request: SttRequest,
            cancel: &CancellationToken,
        ) -> Result<Transcript, VoiceError> {
            let mime = request.clip.mime.split(';').next().unwrap_or("");
            if !matches!(mime, "audio/wav" | "audio/x-wav" | "audio/wave")
                || request.clip.bytes.is_empty()
            {
                return Err(VoiceError::InvalidInput);
            }
            let language = language_arg(request.language.as_deref());
            let bytes = request.clip.bytes;
            let cancel = cancel.clone();
            tauri::async_runtime::spawn_blocking(move || run(&bytes, &language, &cancel))
                .await
                .map_err(|_| VoiceError::Unavailable)?
        }
    }

    /// Escribe el WAV y el guion en la carpeta temporal, los ejecuta y limpia.
    fn run(
        bytes: &[u8],
        language: &str,
        cancel: &CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        let dir = std::env::temp_dir().join(format!("boetos-stt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).map_err(|_| VoiceError::Unavailable)?;
        let outcome = (|| {
            let wav = dir.join("audio.wav");
            let script = dir.join("system_stt.ps1");
            std::fs::write(&wav, bytes).map_err(|_| VoiceError::Unavailable)?;
            std::fs::write(&script, SCRIPT).map_err(|_| VoiceError::Unavailable)?;
            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script)
                .args(["-Wav"])
                .arg(&wav)
                .args(["-Language", language])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .map_err(|error| {
                    log_warn!("voz del sistema (reconocimiento): no se pudo lanzar: {error}");
                    VoiceError::Unavailable
                })?;
            let deadline = Instant::now() + Duration::from_secs(MAX_SECS);
            let status = loop {
                if cancel.is_cancelled() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(VoiceError::Cancelled);
                }
                match child.try_wait() {
                    Ok(Some(status)) => break status,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(VoiceError::Timeout);
                    }
                }
            };
            match status.code() {
                Some(0) => {}
                Some(NO_RECOGNIZER) => return Err(VoiceError::Unsupported),
                _ => return Err(VoiceError::Unavailable),
            }
            let mut text = String::new();
            if let Some(mut out) = child.stdout.take() {
                std::io::Read::read_to_string(&mut out, &mut text)
                    .map_err(|_| VoiceError::Unavailable)?;
            }
            Ok(Transcript {
                text: text.trim().to_owned(),
            })
        })();
        let _ = std::fs::remove_dir_all(&dir);
        outcome
    }

    #[cfg(test)]
    mod tests {
        use super::language_arg;

        #[test]
        fn only_two_letter_languages_reach_the_script() {
            assert_eq!(language_arg(Some("ES")), "es");
            assert_eq!(language_arg(Some("en")), "en");
            assert_eq!(language_arg(Some("es; calc")), "");
            assert_eq!(language_arg(Some("spa")), "");
            assert_eq!(language_arg(None), "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prueba real contra whisper.cpp; solo corre si se indican los tres
    /// archivos: `WHISPER_SERVER`, `WHISPER_MODEL` y `WHISPER_WAV` (con voz).
    /// `cargo test -p boetos --locked -- --ignored local_whisper_server`
    #[tokio::test]
    #[ignore = "necesita whisper-server, un modelo y un WAV con voz"]
    async fn local_whisper_server_transcribes_a_real_recording() {
        let (Ok(exe), Ok(model), Ok(wav)) = (
            std::env::var("WHISPER_SERVER"),
            std::env::var("WHISPER_MODEL"),
            std::env::var("WHISPER_WAV"),
        ) else {
            panic!("faltan WHISPER_SERVER, WHISPER_MODEL o WHISPER_WAV");
        };
        let server = start_local(exe, model, None).await.unwrap();
        let settings = EngineSettings {
            base_url: Some(format!("http://127.0.0.1:{}", server.port)),
            ..EngineSettings::default()
        };
        let stt = registry().build_stt(LOCAL_WHISPER, &settings).unwrap();
        let clip = AudioClip {
            mime: "audio/wav".into(),
            bytes: std::fs::read(wav).unwrap(),
        };
        let out = stt
            .transcribe(
                SttRequest {
                    clip,
                    language: Some("en".into()),
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        println!("transcripción: {}", out.text);
        assert!(out.text.to_lowercase().contains("remember"), "{}", out.text);
    }

    /// Prueba real contra faster-whisper: `FASTER_PYTHON` (python con faster-whisper
    /// instalado), `FASTER_MODEL` (p. ej. `tiny`) y `WHISPER_WAV`.
    #[tokio::test]
    #[ignore = "necesita python con faster-whisper, descarga un modelo y un WAV con voz"]
    async fn faster_whisper_server_transcribes_a_real_recording() {
        let (Ok(python), Ok(model), Ok(wav)) = (
            std::env::var("FASTER_PYTHON"),
            std::env::var("FASTER_MODEL"),
            std::env::var("WHISPER_WAV"),
        ) else {
            panic!("faltan FASTER_PYTHON, FASTER_MODEL o WHISPER_WAV");
        };
        let script = std::env::temp_dir().join("boetos_faster_whisper_server_test.py");
        std::fs::write(&script, FASTER_SCRIPT).unwrap();
        let server = start_local(python, model, Some(script)).await.unwrap();
        let settings = EngineSettings {
            base_url: Some(format!("http://127.0.0.1:{}", server.port)),
            ..EngineSettings::default()
        };
        let stt = registry().build_stt(FASTER_WHISPER, &settings).unwrap();
        let clip = AudioClip {
            mime: "audio/wav".into(),
            bytes: std::fs::read(wav).unwrap(),
        };
        let out = stt
            .transcribe(
                SttRequest {
                    clip,
                    language: Some("en".into()),
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        println!("transcripción: {}", out.text);
        assert!(out.text.to_lowercase().contains("remember"), "{}", out.text);
    }

    #[tokio::test]
    async fn a_missing_program_or_model_is_a_configuration_error() {
        let result = start_local("no-existe.exe".into(), "no-existe.bin".into(), None).await;
        assert_eq!(result.err(), Some("invalid_configuration"));
    }
}

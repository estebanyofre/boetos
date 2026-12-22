//! Voz de Boetos: reconocimiento (STT) y síntesis (TTS) detrás de puertas.
//!
//! La arquitectura es *strategy*: el resto de la app solo conoce los traits
//! [`SpeechToText`] y [`TextToSpeech`]. Cada motor (OpenAI, Gemini, el del
//! sistema operativo, uno futuro) es una implementación intercambiable que se
//! registra por identificador en un [`VoiceRegistry`] y se elige por
//! configuración, sin tocar a quien lo usa. Este crate no importa Tauri ni
//! SQLite: los motores nativos que dependen del SO los aporta el host
//! registrándolos con [`VoiceRegistry::register_stt`] y
//! [`VoiceRegistry::register_tts`].
//!
//! Agregar un motor nuevo son tres pasos: implementar el trait, escribir una
//! función fábrica `fn(&EngineSettings) -> Result<Arc<dyn …>, VoiceError>` y
//! registrarla con su [`EngineInfo`].

mod gemini;
mod http;
mod local;
mod openai;
mod registry;
mod wav;
mod webspeech;

use async_trait::async_trait;
pub use tokio_util::sync::CancellationToken;

pub use local::{FASTER_ID as FASTER_WHISPER, ID as LOCAL_WHISPER};
pub use registry::{EngineInfo, SttFactory, TtsFactory, VoiceRegistry};
pub use wav::pcm16_to_wav;
pub use webspeech::ID as WEB_SPEECH;

/// Audio con su tipo MIME (`audio/webm`, `audio/wav`, `audio/mpeg`…).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioClip {
    /// Tipo MIME del contenido, sin parámetros de códec obligatorios.
    pub mime: String,
    /// Bytes del audio ya codificado.
    pub bytes: Vec<u8>,
}

/// Pedido de reconocimiento.
#[derive(Debug, Clone)]
pub struct SttRequest {
    /// Grabación a transcribir.
    pub clip: AudioClip,
    /// Código de idioma esperado (`es`, `en`) o `None` para detectarlo.
    pub language: Option<String>,
}

/// Texto reconocido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    /// Texto sin espacios sobrantes en los extremos.
    pub text: String,
}

/// Pedido de síntesis.
#[derive(Debug, Clone)]
pub struct TtsRequest {
    /// Texto a decir; no vacío.
    pub text: String,
    /// Voz del motor (su identificador propio) o `None` para la predeterminada.
    pub voice: Option<String>,
    /// Código de idioma (`es`, `en`) para motores que lo necesitan.
    pub language: Option<String>,
}

/// Resultado de sintetizar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Speech {
    /// Audio que debe reproducir quien llamó (motores de nube).
    Audio(AudioClip),
    /// El motor ya lo dijo por el altavoz (motores nativos del sistema).
    SpokenNatively,
}

/// Errores de voz con códigos estables para que el host los traduzca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VoiceError {
    /// La persona o el sistema cortó la operación.
    #[error("voice operation cancelled")]
    Cancelled,
    /// Falta la credencial o el proveedor la rechazó.
    #[error("voice authentication required")]
    AuthRequired,
    /// Límite de uso o cuota del proveedor.
    #[error("voice usage limited")]
    UsageLimited,
    /// Se agotó el tiempo de red.
    #[error("voice provider timed out")]
    Timeout,
    /// Falla de red o del servicio.
    #[error("voice provider unavailable")]
    Unavailable,
    /// El audio o el texto no sirven (vacío, demasiado grande, ilegible).
    #[error("voice input is invalid")]
    InvalidInput,
    /// Configuración inválida (URL, modelo vacío, motor desconocido).
    #[error("voice configuration is invalid")]
    InvalidConfiguration,
    /// El motor no soporta lo pedido en este sistema.
    #[error("voice operation unsupported")]
    Unsupported,
}

impl VoiceError {
    /// Código estable para la interfaz.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::AuthRequired => "auth_required",
            Self::UsageLimited => "usage_limited",
            Self::Timeout => "provider_timeout",
            Self::Unavailable => "provider_unavailable",
            Self::InvalidInput => "invalid_input",
            Self::InvalidConfiguration => "invalid_configuration",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Credencial ya resuelta de un motor de nube.
#[derive(Clone)]
pub enum Credential {
    /// Clave de API.
    ApiKey(String),
    /// Token de portador obtenido por OAuth.
    Bearer(String),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credential(…)")
    }
}

/// Configuración con la que una fábrica arma un motor.
#[derive(Debug, Clone, Default)]
pub struct EngineSettings {
    /// Modelo del motor; vacío usa el predeterminado de [`EngineInfo`].
    pub model: String,
    /// Voz predeterminada (solo síntesis); vacía usa la del motor.
    pub voice: String,
    /// URL base alternativa (servidores compatibles); `None` usa la oficial.
    pub base_url: Option<String>,
    /// Credencial resuelta por el host desde el almacén del SO.
    pub credential: Option<Credential>,
}

/// Puerta de reconocimiento de voz.
#[async_trait]
pub trait SpeechToText: Send + Sync {
    /// Transcribe una grabación.
    ///
    /// # Errores
    /// [`VoiceError::Cancelled`] si `cancel` se dispara; el resto según el motor.
    async fn transcribe(
        &self,
        request: SttRequest,
        cancel: &CancellationToken,
    ) -> Result<Transcript, VoiceError>;
}

/// Puerta de síntesis de voz.
#[async_trait]
pub trait TextToSpeech: Send + Sync {
    /// Sintetiza `request.text`. Un motor nativo habla directamente y devuelve
    /// [`Speech::SpokenNatively`]; uno de nube devuelve el audio.
    ///
    /// # Errores
    /// [`VoiceError::Cancelled`] si `cancel` se dispara; el resto según el motor.
    async fn speak(
        &self,
        request: TtsRequest,
        cancel: &CancellationToken,
    ) -> Result<Speech, VoiceError>;

    /// Corta lo que esté sonando (voz interrumpible). Por defecto no hace nada.
    fn stop(&self) {}

    /// Si un motor nativo sigue hablando; `None` si no lo sabe o si devuelve audio
    /// (ahí lo sabe quien lo reproduce). Permite no escuchar a la propia app.
    fn speaking(&self) -> Option<bool> {
        None
    }
}

/// Tope de audio aceptado para transcribir (25 MiB, el límite común de la nube).
pub const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;
/// Tope de texto por síntesis.
pub const MAX_SPEECH_CHARS: usize = 4_000;

/// Valida un pedido de transcripción antes de llamar a ningún motor.
pub(crate) fn check_clip(clip: &AudioClip) -> Result<(), VoiceError> {
    if clip.bytes.is_empty()
        || clip.bytes.len() > MAX_AUDIO_BYTES
        || !clip.mime.starts_with("audio/")
    {
        return Err(VoiceError::InvalidInput);
    }
    Ok(())
}

/// Valida el texto de una síntesis.
pub(crate) fn check_text(text: &str) -> Result<(), VoiceError> {
    if text.trim().is_empty() || text.chars().count() > MAX_SPEECH_CHARS {
        return Err(VoiceError::InvalidInput);
    }
    Ok(())
}

#[cfg(test)]
mod tests;

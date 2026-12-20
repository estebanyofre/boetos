//! Web Speech API del navegador, como un motor más de reconocimiento.
//!
//! El reconocimiento corre dentro de la ventana (no hay audio que enviar al
//! host), así que este motor se registra solo para figurar en la lista de
//! motores y poder elegirse igual que los demás. El panel lo implementa con la
//! misma interfaz que el resto (`SpeechRecognizer`, en `src/panel/recognizers.ts`).
//! Si algo le pidiera al host transcribir con él, se rechaza como configuración inválida.

use std::sync::Arc;

use crate::{EngineInfo, EngineSettings, SpeechToText, VoiceError};

/// Identificador del motor.
pub const ID: &str = "web-speech";

pub(crate) const STT_INFO: EngineInfo = EngineInfo {
    id: ID,
    label: "Web Speech API (navegador)",
    needs_credential: false,
    default_model: "",
    default_voice: "",
};

/// Fábrica: el host no puede ejecutar este motor.
///
/// # Errores
/// Siempre `InvalidConfiguration`: reconoce el panel, no el host.
pub(crate) fn stt(_: &EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError> {
    Err(VoiceError::InvalidConfiguration)
}

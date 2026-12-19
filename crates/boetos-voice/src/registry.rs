//! Registro de motores: elige la estrategia por identificador.

use std::{collections::BTreeMap, sync::Arc};

use serde::Serialize;

use crate::{
    EngineSettings, SpeechToText, TextToSpeech, VoiceError, gemini, local, openai, webspeech,
};

/// Fábrica de un motor de reconocimiento.
pub type SttFactory = fn(&EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError>;
/// Fábrica de un motor de síntesis.
pub type TtsFactory = fn(&EngineSettings) -> Result<Arc<dyn TextToSpeech>, VoiceError>;

/// Datos de un motor para mostrarlo y configurarlo.
#[derive(Debug, Clone, Serialize)]
pub struct EngineInfo {
    /// Identificador estable (`openai`, `gemini`, `system`…).
    pub id: &'static str,
    /// Nombre para mostrar.
    pub label: &'static str,
    /// Si necesita clave o token para funcionar.
    pub needs_credential: bool,
    /// Modelo que se usa si la configuración no indica uno.
    pub default_model: &'static str,
    /// Voz predeterminada (vacía si no aplica).
    pub default_voice: &'static str,
}

/// Motores de voz disponibles, por identificador.
///
/// `with_defaults` trae los de nube; el host suma los nativos de su sistema.
/// Registrar un id existente lo reemplaza, lo que permite sustituir un motor
/// sin tocar a quien lo consume.
#[derive(Default)]
pub struct VoiceRegistry {
    stt: BTreeMap<&'static str, (EngineInfo, SttFactory)>,
    tts: BTreeMap<&'static str, (EngineInfo, TtsFactory)>,
}

impl VoiceRegistry {
    /// Registro con los motores de nube incluidos (OpenAI y Gemini).
    pub fn with_defaults() -> Self {
        let mut registry = Self::default();
        registry.register_stt(openai::STT_INFO, openai::stt);
        registry.register_tts(openai::TTS_INFO, openai::tts);
        registry.register_stt(gemini::STT_INFO, gemini::stt);
        registry.register_tts(gemini::TTS_INFO, gemini::tts);
        registry.register_stt(local::STT_INFO, local::stt);
        registry.register_stt(local::FASTER_INFO, local::stt);
        registry.register_stt(webspeech::STT_INFO, webspeech::stt);
        registry
    }

    /// Suma (o reemplaza) un motor de reconocimiento.
    pub fn register_stt(&mut self, info: EngineInfo, factory: SttFactory) {
        self.stt.insert(info.id, (info, factory));
    }

    /// Suma (o reemplaza) un motor de síntesis.
    pub fn register_tts(&mut self, info: EngineInfo, factory: TtsFactory) {
        self.tts.insert(info.id, (info, factory));
    }

    /// Motores de reconocimiento disponibles, ordenados por id.
    pub fn stt_engines(&self) -> Vec<EngineInfo> {
        self.stt.values().map(|(info, _)| info.clone()).collect()
    }

    /// Motores de síntesis disponibles, ordenados por id.
    pub fn tts_engines(&self) -> Vec<EngineInfo> {
        self.tts.values().map(|(info, _)| info.clone()).collect()
    }

    /// Arma el motor de reconocimiento `id`.
    ///
    /// # Errores
    /// [`VoiceError::InvalidConfiguration`] si el id no existe o la fábrica
    /// rechaza la configuración.
    pub fn build_stt(
        &self,
        id: &str,
        settings: &EngineSettings,
    ) -> Result<Arc<dyn SpeechToText>, VoiceError> {
        let (_, factory) = self.stt.get(id).ok_or(VoiceError::InvalidConfiguration)?;
        factory(settings)
    }

    /// Arma el motor de síntesis `id`. Mismos errores que [`build_stt`](Self::build_stt).
    pub fn build_tts(
        &self,
        id: &str,
        settings: &EngineSettings,
    ) -> Result<Arc<dyn TextToSpeech>, VoiceError> {
        let (_, factory) = self.tts.get(id).ok_or(VoiceError::InvalidConfiguration)?;
        factory(settings)
    }
}

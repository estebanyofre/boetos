//! Motores de Gemini: transcripción por `generateContent` con audio en línea
//! y síntesis con un modelo TTS que devuelve PCM de 24 kHz.

use std::sync::Arc;

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::Client;
use serde_json::{Value, json};

use crate::{
    AudioClip, CancellationToken, Credential, EngineInfo, EngineSettings, Speech, SpeechToText,
    SttRequest, TextToSpeech, Transcript, TtsRequest, VoiceError, check_clip, check_text,
    http::{base_url, client, send_json},
    pcm16_to_wav,
};

const OFFICIAL: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Tasa de muestreo del PCM que devuelven los modelos TTS de Gemini.
const PCM_RATE: u32 = 24_000;

pub(crate) const STT_INFO: EngineInfo = EngineInfo {
    id: "gemini",
    label: "Gemini",
    needs_credential: true,
    default_model: "gemini-2.5-flash",
    default_voice: "",
};

pub(crate) const TTS_INFO: EngineInfo = EngineInfo {
    id: "gemini",
    label: "Gemini",
    needs_credential: true,
    default_model: "gemini-2.5-flash-preview-tts",
    default_voice: "Kore",
};

/// Datos comunes de un motor Gemini ya validado.
struct Endpoint {
    http: Client,
    base: String,
    credential: Credential,
    model: String,
    voice: String,
}

impl Endpoint {
    /// Valida la configuración; sin credencial da [`VoiceError::AuthRequired`].
    fn new(settings: &EngineSettings, info: &EngineInfo) -> Result<Self, VoiceError> {
        let credential = match &settings.credential {
            Some(Credential::ApiKey(v) | Credential::Bearer(v)) if v.trim().is_empty() => {
                return Err(VoiceError::AuthRequired);
            }
            Some(found) => found.clone(),
            None => return Err(VoiceError::AuthRequired),
        };
        let pick = |own: &str, default: &str| {
            if own.trim().is_empty() {
                default.to_owned()
            } else {
                own.trim().to_owned()
            }
        };
        Ok(Self {
            http: client()?,
            base: base_url(settings.base_url.as_deref(), OFFICIAL)?,
            credential,
            model: pick(&settings.model, info.default_model),
            voice: pick(&settings.voice, info.default_voice),
        })
    }

    /// Pedido `generateContent` con la credencial en la cabecera adecuada
    /// (nunca en la URL, para que no quede en registros).
    fn generate(&self, body: &Value) -> reqwest::RequestBuilder {
        let request = self
            .http
            .post(format!(
                "{}/models/{}:generateContent",
                self.base, self.model
            ))
            .json(body);
        match &self.credential {
            Credential::ApiKey(key) => request.header("x-goog-api-key", key),
            Credential::Bearer(token) => request.bearer_auth(token),
        }
    }
}

struct GeminiStt(Endpoint);
struct GeminiTts(Endpoint);

/// Fábrica del reconocimiento de Gemini.
pub(crate) fn stt(settings: &EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError> {
    Ok(Arc::new(GeminiStt(Endpoint::new(settings, &STT_INFO)?)))
}

/// Fábrica de la síntesis de Gemini.
pub(crate) fn tts(settings: &EngineSettings) -> Result<Arc<dyn TextToSpeech>, VoiceError> {
    Ok(Arc::new(GeminiTts(Endpoint::new(settings, &TTS_INFO)?)))
}

#[async_trait]
impl SpeechToText for GeminiStt {
    async fn transcribe(
        &self,
        request: SttRequest,
        cancel: &CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        check_clip(&request.clip)?;
        let hint = request
            .language
            .filter(|l| !l.is_empty())
            .map(|l| format!(" El idioma esperado es «{l}»."))
            .unwrap_or_default();
        let body = json!({"contents": [{"parts": [
            {"text": format!("Transcribí fielmente este audio. Respondé solo con el texto dicho, sin comentarios.{hint}")},
            {"inline_data": {"mime_type": request.clip.mime.split(';').next().unwrap_or("audio/webm"),
                             "data": STANDARD.encode(&request.clip.bytes)}},
        ]}]});
        let json = send_json(self.0.generate(&body), cancel).await?;
        let text = json["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or(VoiceError::Unavailable)?;
        Ok(Transcript {
            text: text.trim().to_owned(),
        })
    }
}

#[async_trait]
impl TextToSpeech for GeminiTts {
    async fn speak(
        &self,
        request: TtsRequest,
        cancel: &CancellationToken,
    ) -> Result<Speech, VoiceError> {
        check_text(&request.text)?;
        let voice = request
            .voice
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.0.voice.clone());
        let body = json!({
            "contents": [{"parts": [{"text": request.text}]}],
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": voice}}},
            },
        });
        let json = send_json(self.0.generate(&body), cancel).await?;
        let data = json["candidates"][0]["content"]["parts"][0]["inlineData"]["data"]
            .as_str()
            .ok_or(VoiceError::Unavailable)?;
        let pcm = STANDARD.decode(data).map_err(|_| VoiceError::Unavailable)?;
        if pcm.is_empty() {
            return Err(VoiceError::Unavailable);
        }
        Ok(Speech::Audio(AudioClip {
            mime: "audio/wav".into(),
            bytes: pcm16_to_wav(&pcm, PCM_RATE),
        }))
    }
}

//! Motores de OpenAI (y servidores compatibles): `audio/transcriptions` y `audio/speech`.

use std::sync::Arc;

use async_trait::async_trait;
use reqwest::{
    Client,
    multipart::{Form, Part},
};
use serde_json::{Value, json};

use crate::{
    AudioClip, CancellationToken, Credential, EngineInfo, EngineSettings, Speech, SpeechToText,
    SttRequest, TextToSpeech, Transcript, TtsRequest, VoiceError, check_clip, check_text,
    http::{base_url, client, send, send_json},
};

const OFFICIAL: &str = "https://api.openai.com/v1";

pub(crate) const STT_INFO: EngineInfo = EngineInfo {
    id: "openai",
    label: "OpenAI",
    needs_credential: true,
    default_model: "whisper-1",
    default_voice: "",
};

pub(crate) const TTS_INFO: EngineInfo = EngineInfo {
    id: "openai",
    label: "OpenAI",
    needs_credential: true,
    default_model: "gpt-4o-mini-tts",
    default_voice: "alloy",
};

/// Datos comunes de un motor OpenAI ya validado.
struct Endpoint {
    http: Client,
    base: String,
    token: String,
    model: String,
    voice: String,
}

impl Endpoint {
    /// Valida la configuración y arma el cliente. Falta de credencial o URL
    /// inválida dan [`VoiceError::AuthRequired`] e `InvalidConfiguration`.
    fn new(settings: &EngineSettings, info: &EngineInfo) -> Result<Self, VoiceError> {
        let token = match &settings.credential {
            Some(Credential::ApiKey(v) | Credential::Bearer(v)) if !v.trim().is_empty() => {
                v.clone()
            }
            _ => return Err(VoiceError::AuthRequired),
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
            token,
            model: pick(&settings.model, info.default_model),
            voice: pick(&settings.voice, info.default_voice),
        })
    }
}

struct OpenAiStt(Endpoint);
struct OpenAiTts(Endpoint);

/// Fábrica del reconocimiento de OpenAI.
pub(crate) fn stt(settings: &EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError> {
    Ok(Arc::new(OpenAiStt(Endpoint::new(settings, &STT_INFO)?)))
}

/// Fábrica de la síntesis de OpenAI.
pub(crate) fn tts(settings: &EngineSettings) -> Result<Arc<dyn TextToSpeech>, VoiceError> {
    Ok(Arc::new(OpenAiTts(Endpoint::new(settings, &TTS_INFO)?)))
}

/// Extensión de archivo que el servicio usa para deducir el formato.
fn extension(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or("") {
        "audio/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/m4a" => "m4a",
        "audio/flac" => "flac",
        _ => "webm",
    }
}

#[async_trait]
impl SpeechToText for OpenAiStt {
    async fn transcribe(
        &self,
        request: SttRequest,
        cancel: &CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        check_clip(&request.clip)?;
        let e = &self.0;
        let file = Part::bytes(request.clip.bytes)
            .file_name(format!("audio.{}", extension(&request.clip.mime)))
            .mime_str(request.clip.mime.split(';').next().unwrap_or("audio/webm"))
            .map_err(|_| VoiceError::InvalidInput)?;
        let mut form = Form::new()
            .part("file", file)
            .text("model", e.model.clone());
        if let Some(language) = request.language.filter(|l| !l.is_empty()) {
            form = form.text("language", language);
        }
        let json = send_json(
            e.http
                .post(format!("{}/audio/transcriptions", e.base))
                .bearer_auth(&e.token)
                .multipart(form),
            cancel,
        )
        .await?;
        let text = json
            .get("text")
            .and_then(Value::as_str)
            .ok_or(VoiceError::Unavailable)?;
        Ok(Transcript {
            text: text.trim().to_owned(),
        })
    }
}

#[async_trait]
impl TextToSpeech for OpenAiTts {
    async fn speak(
        &self,
        request: TtsRequest,
        cancel: &CancellationToken,
    ) -> Result<Speech, VoiceError> {
        check_text(&request.text)?;
        let e = &self.0;
        let voice = request
            .voice
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| e.voice.clone());
        let bytes = send(
            e.http
                .post(format!("{}/audio/speech", e.base))
                .bearer_auth(&e.token)
                .json(&json!({"model": e.model, "input": request.text, "voice": voice, "response_format": "mp3"})),
            cancel,
        )
        .await?;
        if bytes.is_empty() {
            return Err(VoiceError::Unavailable);
        }
        Ok(Speech::Audio(AudioClip {
            mime: "audio/mpeg".into(),
            bytes,
        }))
    }
}

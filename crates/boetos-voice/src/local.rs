//! Reconocimiento local con el servidor de whisper.cpp (`whisper-server`).
//!
//! El servidor corre en esta misma máquina (el host lo lanza y lo vigila) y
//! habla HTTP por loopback: el audio nunca sale del equipo. Acepta WAV, MP3 y
//! FLAC; no decodifica WebM/Opus, así que el llamador debe enviar WAV.

use std::sync::Arc;

use async_trait::async_trait;
use reqwest::{
    Client,
    multipart::{Form, Part},
};
use serde_json::Value;

use crate::{
    CancellationToken, EngineInfo, EngineSettings, SpeechToText, SttRequest, Transcript,
    VoiceError, check_clip,
    http::{base_url, client, send_json},
};

/// Identificador del motor.
pub const ID: &str = "whisper-local";

pub(crate) const STT_INFO: EngineInfo = EngineInfo {
    id: ID,
    label: "Whisper local (whisper.cpp)",
    needs_credential: false,
    default_model: "",
    default_voice: "",
};

/// Identificador del motor basado en faster-whisper (Python). Habla el mismo protocolo.
pub const FASTER_ID: &str = "faster-whisper";

pub(crate) const FASTER_INFO: EngineInfo = EngineInfo {
    id: FASTER_ID,
    label: "faster-whisper local (Python)",
    needs_credential: false,
    default_model: "base",
    default_voice: "",
};

struct LocalWhisper {
    http: Client,
    base: String,
}

/// Fábrica: exige una URL base de loopback (la del servidor local ya lanzado).
///
/// # Errores
/// `InvalidConfiguration` si falta la URL o apunta fuera de esta máquina.
pub(crate) fn stt(settings: &EngineSettings) -> Result<Arc<dyn SpeechToText>, VoiceError> {
    let raw = settings
        .base_url
        .as_deref()
        .ok_or(VoiceError::InvalidConfiguration)?;
    let base = base_url(Some(raw), raw)?;
    let url = reqwest::Url::parse(&base).map_err(|_| VoiceError::InvalidConfiguration)?;
    if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
        return Err(VoiceError::InvalidConfiguration);
    }
    Ok(Arc::new(LocalWhisper {
        http: client()?,
        base,
    }))
}

#[async_trait]
impl SpeechToText for LocalWhisper {
    async fn transcribe(
        &self,
        request: SttRequest,
        cancel: &CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        check_clip(&request.clip)?;
        let mime = request.clip.mime.split(';').next().unwrap_or("");
        let extension = match mime {
            "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
            "audio/mpeg" | "audio/mp3" => "mp3",
            "audio/flac" => "flac",
            _ => return Err(VoiceError::InvalidInput),
        };
        let file = Part::bytes(request.clip.bytes)
            .file_name(format!("audio.{extension}"))
            .mime_str(mime)
            .map_err(|_| VoiceError::InvalidInput)?;
        let language = request
            .language
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "auto".into());
        let form = Form::new()
            .part("file", file)
            .text("response_format", "json")
            .text("temperature", "0")
            .text("language", language);
        let json = send_json(
            self.http
                .post(format!("{}/inference", self.base))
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

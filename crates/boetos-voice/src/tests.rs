use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;

/// Servidor local que responde una vez con `status` y `body`, y guarda la petición cruda.
async fn serve(
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
) -> (String, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(String::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buf = vec![0u8; 65536];
        loop {
            let n = socket.read(&mut buf).await.unwrap_or(0);
            request.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&request).into_owned();
            if let Some(split) = text.find("\r\n\r\n") {
                let length = text[..split]
                    .to_lowercase()
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("content-length: ")
                            .and_then(|v| v.parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if request.len() >= split + 4 + length {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        *log.lock().unwrap() = String::from_utf8_lossy(&request).into_owned();
        let head = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body).await;
    });
    (base, seen)
}

fn key(base: &str, model: &str) -> EngineSettings {
    EngineSettings {
        model: model.into(),
        voice: String::new(),
        base_url: Some(base.into()),
        credential: Some(Credential::ApiKey("sk-secreto".into())),
    }
}

fn clip() -> AudioClip {
    AudioClip {
        mime: "audio/webm;codecs=opus".into(),
        bytes: vec![1, 2, 3, 4],
    }
}

#[tokio::test]
async fn openai_transcribes_with_a_multipart_request_and_a_bearer_key() {
    let (base, seen) = serve(
        200,
        "application/json",
        br#"{"text":" hola mundo "}"#.to_vec(),
    )
    .await;
    let stt = VoiceRegistry::with_defaults()
        .build_stt("openai", &key(&base, ""))
        .unwrap();
    let out = stt
        .transcribe(
            SttRequest {
                clip: clip(),
                language: Some("es".into()),
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.text, "hola mundo");
    let request = seen.lock().unwrap().to_lowercase();
    assert!(request.contains("post /audio/transcriptions"), "{request}");
    assert!(request.contains("authorization: bearer sk-secreto"));
    assert!(request.contains("whisper-1") && request.contains("multipart/form-data"));
}

#[tokio::test]
async fn openai_speaks_by_returning_audio_to_play() {
    let (base, seen) = serve(200, "audio/mpeg", vec![9, 9, 9]).await;
    let tts = VoiceRegistry::with_defaults()
        .build_tts("openai", &key(&base, ""))
        .unwrap();
    let out = tts
        .speak(
            TtsRequest {
                text: "Hola".into(),
                voice: None,
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        out,
        Speech::Audio(AudioClip {
            mime: "audio/mpeg".into(),
            bytes: vec![9, 9, 9]
        })
    );
    let request = seen.lock().unwrap().clone();
    assert!(
        request.contains("\"voice\":\"alloy\"") && request.contains("gpt-4o-mini-tts"),
        "{request}"
    );
}

#[tokio::test]
async fn gemini_transcribes_with_inline_audio_and_keeps_the_key_out_of_the_url() {
    let body = r#"{"candidates":[{"content":{"parts":[{"text":"buen día"}]}}]}"#
        .as_bytes()
        .to_vec();
    let (base, seen) = serve(200, "application/json", body).await;
    let stt = VoiceRegistry::with_defaults()
        .build_stt("gemini", &key(&base, ""))
        .unwrap();
    let out = stt
        .transcribe(
            SttRequest {
                clip: clip(),
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.text, "buen día");
    let request = seen.lock().unwrap().clone();
    let first = request.lines().next().unwrap();
    assert!(
        first.contains("/models/gemini-2.5-flash:generateContent") && !first.contains("sk-secreto"),
        "{first}"
    );
    assert!(
        request
            .to_lowercase()
            .contains("x-goog-api-key: sk-secreto")
    );
    assert!(
        request.contains("\"mime_type\":\"audio/webm\""),
        "el parámetro de códec debe quitarse: {request}"
    );
}

#[tokio::test]
async fn gemini_speech_arrives_as_pcm_and_leaves_as_a_playable_wav() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let pcm = vec![0u8, 1, 2, 3];
    let body = format!(
        r#"{{"candidates":[{{"content":{{"parts":[{{"inlineData":{{"mimeType":"audio/L16;rate=24000","data":"{}"}}}}]}}}}]}}"#,
        STANDARD.encode(&pcm)
    );
    let (base, _) = serve(200, "application/json", body.into_bytes()).await;
    let tts = VoiceRegistry::with_defaults()
        .build_tts("gemini", &key(&base, ""))
        .unwrap();
    let Speech::Audio(audio) = tts
        .speak(
            TtsRequest {
                text: "Hola".into(),
                voice: None,
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap()
    else {
        panic!("se esperaba audio");
    };
    assert_eq!(audio.mime, "audio/wav");
    assert_eq!(&audio.bytes[..4], b"RIFF");
    assert_eq!(&audio.bytes[8..12], b"WAVE");
    assert_eq!(&audio.bytes[44..], pcm.as_slice());
}

#[tokio::test]
async fn provider_errors_map_to_stable_codes() {
    for (status, expected) in [
        (401, VoiceError::AuthRequired),
        (429, VoiceError::UsageLimited),
        (500, VoiceError::Unavailable),
    ] {
        let (base, _) = serve(status, "application/json", b"{}".to_vec()).await;
        let stt = VoiceRegistry::with_defaults()
            .build_stt("openai", &key(&base, ""))
            .unwrap();
        let err = stt
            .transcribe(
                SttRequest {
                    clip: clip(),
                    language: None,
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(err, expected, "estado {status}");
    }
}

#[tokio::test]
async fn invalid_input_never_reaches_the_network() {
    let stt = VoiceRegistry::with_defaults()
        .build_stt("openai", &key("http://127.0.0.1:9", ""))
        .unwrap();
    let empty = AudioClip {
        mime: "audio/webm".into(),
        bytes: vec![],
    };
    let not_audio = AudioClip {
        mime: "text/plain".into(),
        bytes: vec![1],
    };
    for bad in [empty, not_audio] {
        let err = stt
            .transcribe(
                SttRequest {
                    clip: bad,
                    language: None,
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(err, VoiceError::InvalidInput);
    }
    let tts = VoiceRegistry::with_defaults()
        .build_tts("openai", &key("http://127.0.0.1:9", ""))
        .unwrap();
    let err = tts
        .speak(
            TtsRequest {
                text: "   ".into(),
                voice: None,
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(err, VoiceError::InvalidInput);
}

#[tokio::test]
async fn a_cancelled_call_stops_without_an_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (_socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    });
    let stt = VoiceRegistry::with_defaults()
        .build_stt("openai", &key(&base, ""))
        .unwrap();
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let err = stt
        .transcribe(
            SttRequest {
                clip: clip(),
                language: None,
            },
            &cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(err, VoiceError::Cancelled);
}

#[test]
fn configuration_is_validated_when_the_engine_is_built() {
    let registry = VoiceRegistry::with_defaults();
    let none = EngineSettings::default();
    assert_eq!(
        registry.build_stt("openai", &none).err(),
        Some(VoiceError::AuthRequired)
    );
    assert_eq!(
        registry.build_tts("nope", &none).err(),
        Some(VoiceError::InvalidConfiguration)
    );
    let remote_http = key("http://example.com/v1", "");
    assert_eq!(
        registry.build_stt("openai", &remote_http).err(),
        Some(VoiceError::InvalidConfiguration)
    );
    let with_query = key("https://example.com/v1?x=1", "");
    assert_eq!(
        registry.build_tts("gemini", &with_query).err(),
        Some(VoiceError::InvalidConfiguration)
    );
}

/// Un motor propio: demuestra que la estrategia se cambia registrando otro.
struct Shouting;

#[async_trait]
impl SpeechToText for Shouting {
    async fn transcribe(
        &self,
        _: SttRequest,
        _: &CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        Ok(Transcript {
            text: "HOLA".into(),
        })
    }
}

#[tokio::test]
async fn an_engine_is_swapped_by_registering_another_under_the_same_id() {
    let mut registry = VoiceRegistry::with_defaults();
    let info = EngineInfo {
        id: "openai",
        label: "Reemplazo",
        needs_credential: false,
        default_model: "",
        default_voice: "",
    };
    registry.register_stt(info, |_| Ok(Arc::new(Shouting)));
    let stt = registry
        .build_stt("openai", &EngineSettings::default())
        .unwrap();
    let out = stt
        .transcribe(
            SttRequest {
                clip: clip(),
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.text, "HOLA");
    let labels: Vec<_> = registry
        .stt_engines()
        .into_iter()
        .map(|e| e.label)
        .collect();
    assert_eq!(
        labels,
        [
            "faster-whisper local (Python)",
            "Gemini",
            "Reemplazo",
            "Web Speech API (navegador)",
            "Whisper local (whisper.cpp)"
        ]
    );
}

fn wav_clip() -> AudioClip {
    AudioClip {
        mime: "audio/wav".into(),
        bytes: pcm16_to_wav(&[0, 0, 1, 1], 16_000),
    }
}

#[tokio::test]
async fn local_whisper_posts_a_wav_to_the_loopback_server_without_credentials() {
    let (base, seen) = serve(
        200,
        "application/json",
        br#"{"text":" hola local \n"}"#.to_vec(),
    )
    .await;
    let settings = EngineSettings {
        base_url: Some(base),
        ..EngineSettings::default()
    };
    let stt = VoiceRegistry::with_defaults()
        .build_stt(LOCAL_WHISPER, &settings)
        .unwrap();
    let out = stt
        .transcribe(
            SttRequest {
                clip: wav_clip(),
                language: Some("es".into()),
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.text, "hola local");
    let request = seen.lock().unwrap().to_lowercase();
    assert!(request.contains("post /inference"), "{request}");
    assert!(
        !request.contains("authorization"),
        "no lleva credenciales: {request}"
    );
    assert!(
        request.contains("name=\"language\"") && request.contains("audio.wav"),
        "{request}"
    );
}

#[tokio::test]
async fn local_whisper_refuses_remote_servers_and_formats_it_cannot_decode() {
    let registry = VoiceRegistry::with_defaults();
    for bad in [
        None,
        Some("https://example.com".to_owned()),
        Some("http://192.168.1.5:8080".to_owned()),
    ] {
        let settings = EngineSettings {
            base_url: bad,
            ..EngineSettings::default()
        };
        assert_eq!(
            registry.build_stt(LOCAL_WHISPER, &settings).err(),
            Some(VoiceError::InvalidConfiguration)
        );
    }
    let settings = EngineSettings {
        base_url: Some("http://127.0.0.1:9".into()),
        ..EngineSettings::default()
    };
    let stt = registry.build_stt(LOCAL_WHISPER, &settings).unwrap();
    let webm = AudioClip {
        mime: "audio/webm;codecs=opus".into(),
        bytes: vec![1, 2, 3],
    };
    let err = stt
        .transcribe(
            SttRequest {
                clip: webm,
                language: None,
            },
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(err, VoiceError::InvalidInput);
}

#[tokio::test]
async fn web_speech_is_listed_but_the_host_cannot_run_it() {
    let registry = VoiceRegistry::with_defaults();
    assert!(
        registry
            .stt_engines()
            .iter()
            .any(|e| e.id == WEB_SPEECH && !e.needs_credential)
    );
    assert_eq!(
        registry
            .build_stt(WEB_SPEECH, &EngineSettings::default())
            .err(),
        Some(VoiceError::InvalidConfiguration)
    );
}

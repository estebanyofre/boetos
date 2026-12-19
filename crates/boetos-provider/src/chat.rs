//! Conversación libre con streaming sobre las familias de API soportadas.
//!
//! A diferencia de la revisión (salida JSON validada), aquí el modelo responde
//! en texto. El texto del modelo es siempre no confiable: el llamador lo
//! muestra como texto, nunca como HTML, y no le concede ningún permiso.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    CancellationToken, ProviderError, ProviderKind, TokenUsage,
    models::{ANTHROPIC_VERSION, classify, client, join, sensitive, validate},
    sse::SseDecoder,
};

/// Silencio máximo tolerado entre dos fragmentos del stream.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MESSAGES: usize = 200;
const MAX_INPUT_CHARS: usize = 1_000_000;
const MAX_REPLY_BYTES: usize = 1024 * 1024;
/// Tope de salida por respuesta que exige la API de Mensajes.
const ANTHROPIC_MAX_TOKENS: u32 = 4096;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

/// Autor de un mensaje de la conversación.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    /// Instrucciones de la aplicación.
    System,
    /// La persona.
    User,
    /// El modelo.
    Assistant,
}

/// Un turno de la conversación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Autor del turno.
    pub role: ChatRole,
    /// Texto del turno.
    pub content: String,
}

/// Respuesta completa una vez cerrado el stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatReply {
    /// Texto íntegro; coincide con la concatenación de los fragmentos emitidos.
    pub text: String,
    /// Consumo informado por el proveedor, si lo informó.
    pub usage: Option<TokenUsage>,
}

/// Cuerpo y URL de la petición según la familia.
fn request(
    kind: ProviderKind,
    base: &url::Url,
    model: &str,
    messages: &[ChatMessage],
) -> Result<(url::Url, Value), ProviderError> {
    match kind {
        ProviderKind::OpenAi | ProviderKind::Compatible | ProviderKind::Ollama => {
            let path = if kind == ProviderKind::Ollama {
                "/v1/chat/completions"
            } else {
                "/chat/completions"
            };
            let wire: Vec<Value> = messages
                .iter()
                .map(|m| json!({"role": m.role, "content": m.content}))
                .collect();
            Ok((
                join(base, path)?,
                json!({"model": model, "messages": wire, "stream": true,
                       "stream_options": {"include_usage": true}}),
            ))
        }
        ProviderKind::Anthropic => {
            let system: Vec<&str> = messages
                .iter()
                .filter(|m| m.role == ChatRole::System)
                .map(|m| m.content.as_str())
                .collect();
            let turns: Vec<Value> = messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| json!({"role": m.role, "content": m.content}))
                .collect();
            let mut body = json!({"model": model, "max_tokens": ANTHROPIC_MAX_TOKENS,
                                  "messages": turns, "stream": true});
            if !system.is_empty() {
                body["system"] = json!(system.join("\n\n"));
            }
            Ok((join(base, "/messages")?, body))
        }
        ProviderKind::Gemini => {
            if model.contains(['/', '?', '#', ':', '%']) {
                return Err(ProviderError::InvalidConfiguration);
            }
            let part = |text: &str| json!({"parts": [{"text": text}]});
            let system: Vec<&str> = messages
                .iter()
                .filter(|m| m.role == ChatRole::System)
                .map(|m| m.content.as_str())
                .collect();
            let contents: Vec<Value> = messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| {
                    let role = if m.role == ChatRole::User {
                        "user"
                    } else {
                        "model"
                    };
                    json!({"role": role, "parts": [{"text": m.content}]})
                })
                .collect();
            let mut body = json!({"contents": contents});
            if !system.is_empty() {
                body["systemInstruction"] = part(&system.join("\n\n"));
            }
            let mut url = join(base, &format!("/models/{model}:streamGenerateContent"))?;
            url.query_pairs_mut().append_pair("alt", "sse");
            Ok((url, body))
        }
    }
}

/// Extrae el texto y el consumo de un evento del stream.
fn parse_event(
    kind: ProviderKind,
    data: &[u8],
) -> Result<(Option<String>, Option<TokenUsage>), ProviderError> {
    let json: Value = serde_json::from_slice(data).map_err(|_| ProviderError::InvalidOutput)?;
    if kind == ProviderKind::Anthropic {
        let number = |v: &Value| v.as_u64().unwrap_or(0);
        return match json["type"].as_str() {
            Some("content_block_delta") => Ok((
                json["delta"]["text"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned),
                None,
            )),
            Some("message_start") => Ok((
                None,
                Some(TokenUsage {
                    input_tokens: number(&json["message"]["usage"]["input_tokens"]),
                    output_tokens: number(&json["message"]["usage"]["output_tokens"]),
                }),
            )),
            Some("message_delta") => Ok((
                None,
                Some(TokenUsage {
                    input_tokens: 0,
                    output_tokens: number(&json["usage"]["output_tokens"]),
                }),
            )),
            Some("error") => Err(ProviderError::ProviderUnavailable),
            _ => Ok((None, None)),
        };
    }
    if kind == ProviderKind::Gemini {
        let text: String = json["candidates"][0]["content"]["parts"]
            .as_array()
            .map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect())
            .unwrap_or_default();
        let usage = json["usageMetadata"].as_object().map(|u| TokenUsage {
            input_tokens: u
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            output_tokens: u
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        });
        Ok(((!text.is_empty()).then_some(text), usage))
    } else {
        let text = json["choices"][0]["delta"]["content"]
            .as_str()
            .filter(|t| !t.is_empty());
        let usage = json["usage"].as_object().map(|u| TokenUsage {
            input_tokens: u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0),
            output_tokens: u
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        });
        Ok((text.map(str::to_owned), usage))
    }
}

/// Envía la conversación y emite el texto a medida que llega.
///
/// `messages` debe ser no vacío (hasta 200 turnos y 1 000 000 de caracteres);
/// `model` es un id devuelto por [`crate::list_models`]. `credential` sigue las
/// mismas reglas que en el listado. `on_fragment` recibe cada trozo de texto
/// sin esperar: debe volver rápido. Devuelve el texto completo y el consumo.
///
/// # Errores
/// `InvalidConfiguration` (entrada fuera de rango o URL insegura),
/// `AuthRequired`, `UsageLimited`, `ProviderTimeout`, `ProviderUnavailable`,
/// `InvalidOutput` (evento no reconocible, respuesta vacía o mayor a 1 MiB) y
/// `Cancelled`. Tras un error el texto ya emitido es parcial y debe descartarse.
pub async fn chat(
    kind: ProviderKind,
    base_url: Option<&str>,
    credential: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    cancel: &CancellationToken,
    on_fragment: &mut (dyn for<'a> FnMut(&'a str) + Send),
) -> Result<ChatReply, ProviderError> {
    if model.trim().is_empty()
        || model.chars().any(char::is_control)
        || messages.is_empty()
        || messages.len() > MAX_MESSAGES
        || messages
            .iter()
            .map(|m| m.content.chars().count())
            .sum::<usize>()
            > MAX_INPUT_CHARS
    {
        return Err(ProviderError::InvalidConfiguration);
    }
    let base = base_url
        .or(kind.default_base_url())
        .ok_or(ProviderError::InvalidConfiguration)?;
    let (base, loopback) = validate(base)?;
    let credential = match credential {
        Some(c) if !c.is_empty() && !c.chars().any(char::is_whitespace) => Some(c),
        None if loopback && !matches!(kind, ProviderKind::Gemini | ProviderKind::Anthropic) => None,
        _ => return Err(ProviderError::AuthRequired),
    };
    let (url, body) = request(kind, &base, model, messages)?;
    let mut builder = client(IDLE_TIMEOUT)?
        .post(url)
        .header("accept", "text/event-stream")
        .json(&body);
    if let Some(secret) = credential {
        builder = if kind == ProviderKind::Gemini {
            builder.header("x-goog-api-key", sensitive(secret)?)
        } else if kind == ProviderKind::Anthropic {
            builder
                .header("x-api-key", sensitive(secret)?)
                .header("anthropic-version", ANTHROPIC_VERSION)
        } else {
            builder.header("authorization", sensitive(&format!("Bearer {secret}"))?)
        };
    }
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
        sent = builder.send() => sent.map_err(|e| {
            if e.is_timeout() { ProviderError::ProviderTimeout } else { ProviderError::ProviderUnavailable }
        })?,
    };
    let status = response.status();
    if !status.is_success() {
        // Se drena un tramo acotado para liberar la conexión; el cuerpo no se conserva.
        let mut drained = 0;
        while drained < MAX_ERROR_BODY_BYTES {
            match response.chunk().await {
                Ok(Some(c)) => drained += c.len(),
                _ => break,
            }
        }
        return Err(classify(status, response.headers().get("retry-after")));
    }
    let mut decoder = SseDecoder::new();
    let (mut text, mut usage, mut done) = (String::new(), None::<TokenUsage>, false);
    while !done {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            next = response.chunk() => next.map_err(|e| {
                if e.is_timeout() { ProviderError::ProviderTimeout } else { ProviderError::ProviderUnavailable }
            })?,
        };
        let Some(chunk) = chunk else { break };
        for &byte in chunk.iter() {
            let Some(event) = decoder.push(byte)? else {
                continue;
            };
            if event == b"[DONE]" {
                done = true;
                break;
            }
            let (fragment, counted) = parse_event(kind, &event)?;
            usage = match (usage, counted) {
                (Some(a), Some(b)) => Some(TokenUsage {
                    input_tokens: a.input_tokens.max(b.input_tokens),
                    output_tokens: a.output_tokens.max(b.output_tokens),
                }),
                (a, b) => b.or(a),
            };
            if let Some(fragment) = fragment {
                if text.len() + fragment.len() > MAX_REPLY_BYTES {
                    return Err(ProviderError::InvalidOutput);
                }
                on_fragment(&fragment);
                text.push_str(&fragment);
            }
        }
    }
    if text.is_empty() {
        return Err(ProviderError::InvalidOutput);
    }
    Ok(ChatReply { text, usage })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    async fn serve(status: u16, body: String) -> (String, Arc<Mutex<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(String::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut buf = vec![0u8; 8192];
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
                    if request.len() >= split + 4 + length || n == 0 {
                        break;
                    }
                } else if n == 0 {
                    break;
                }
            }
            *log.lock().unwrap() = String::from_utf8_lossy(&request).into_owned();
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        });
        (base, seen)
    }

    fn conversation() -> Vec<ChatMessage> {
        vec![
            ChatMessage {
                role: ChatRole::System,
                content: "Sé breve.".into(),
            },
            ChatMessage {
                role: ChatRole::User,
                content: "Hola".into(),
            },
            ChatMessage {
                role: ChatRole::Assistant,
                content: "¿Qué necesitás?".into(),
            },
            ChatMessage {
                role: ChatRole::User,
                content: "Un saludo".into(),
            },
        ]
    }

    #[tokio::test]
    async fn openai_family_streams_fragments_and_reports_usage() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Ho\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"la ñ\"}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\n",
            "data: [DONE]\n\n"
        );
        let (base, seen) = serve(200, body.into()).await;
        let mut fragments = Vec::new();
        let reply = chat(
            ProviderKind::Compatible,
            Some(&base),
            Some("sk-x"),
            "m1",
            &conversation(),
            &CancellationToken::new(),
            &mut |f: &str| fragments.push(f.to_owned()),
        )
        .await
        .unwrap();
        assert_eq!(reply.text, "Hola ñ");
        assert_eq!(fragments, ["Ho", "la ñ"]);
        assert_eq!(
            reply.usage,
            Some(TokenUsage {
                input_tokens: 7,
                output_tokens: 3
            })
        );
        let request = seen.lock().unwrap().clone();
        assert!(request.starts_with("POST /chat/completions "), "{request}");
        assert!(
            request
                .to_lowercase()
                .contains("authorization: bearer sk-x")
        );
        assert!(request.contains("\"stream\":true") && request.contains("\"model\":\"m1\""));
        assert!(request.contains("\"role\":\"assistant\""));
    }

    #[tokio::test]
    async fn ollama_uses_its_openai_route_without_credential() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n";
        let (base, seen) = serve(200, body.into()).await;
        let reply = chat(
            ProviderKind::Ollama,
            Some(&base),
            None,
            "qwen3",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.text, "ok");
        let request = seen.lock().unwrap().clone();
        assert!(
            request.starts_with("POST /v1/chat/completions "),
            "{request}"
        );
        assert!(!request.to_lowercase().contains("authorization"));
    }

    #[tokio::test]
    async fn gemini_maps_roles_system_and_streams_parts() {
        let body = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Buen\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"os días\"}]}}],\"usageMetadata\":{\"promptTokenCount\":9,\"candidatesTokenCount\":4}}\n\n"
        );
        let (base, seen) = serve(200, body.into()).await;
        let reply = chat(
            ProviderKind::Gemini,
            Some(&format!("{base}/v1beta")),
            Some("g-key"),
            "gemini-pro",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.text, "Buenos días");
        assert_eq!(
            reply.usage,
            Some(TokenUsage {
                input_tokens: 9,
                output_tokens: 4
            })
        );
        let request = seen.lock().unwrap().clone();
        let first_line = request.lines().next().unwrap();
        assert!(
            first_line.starts_with("POST /v1beta/models/gemini-pro:streamGenerateContent?alt=sse "),
            "{first_line}"
        );
        assert!(!first_line.contains("g-key"));
        assert!(request.to_lowercase().contains("x-goog-api-key: g-key"));
        assert!(
            request.contains("\"systemInstruction\"") && request.contains("\"role\":\"model\"")
        );
        assert!(!request.contains("\"role\":\"system\""));
    }

    #[tokio::test]
    async fn errors_are_classified_and_bad_input_never_reaches_the_network() {
        let (base, _) = serve(401, "secret-body".into()).await;
        let error = chat(
            ProviderKind::Compatible,
            Some(&base),
            None,
            "m",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
        )
        .await
        .unwrap_err();
        assert_eq!(error, ProviderError::AuthRequired);
        let (base, _) = serve(200, "data: no-json\n\n".into()).await;
        let error = chat(
            ProviderKind::Compatible,
            Some(&base),
            None,
            "m",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
        )
        .await
        .unwrap_err();
        assert_eq!(error, ProviderError::InvalidOutput);
        let t = CancellationToken::new();
        for (kind, base, credential, model, messages, expected) in [
            (
                ProviderKind::OpenAi,
                None,
                None,
                "m",
                conversation(),
                ProviderError::AuthRequired,
            ),
            (
                ProviderKind::Compatible,
                Some("http://example.com/v1"),
                Some("k"),
                "m",
                conversation(),
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Compatible,
                Some("http://127.0.0.1:1"),
                None,
                "",
                conversation(),
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Compatible,
                Some("http://127.0.0.1:1"),
                None,
                "m",
                vec![],
                ProviderError::InvalidConfiguration,
            ),
            (
                ProviderKind::Gemini,
                Some("http://127.0.0.1:1"),
                Some("k"),
                "a/b",
                conversation(),
                ProviderError::InvalidConfiguration,
            ),
        ] {
            let error = chat(
                kind,
                base,
                credential,
                model,
                &messages,
                &t,
                &mut |_: &str| {},
            )
            .await
            .unwrap_err();
            assert_eq!(error, expected);
        }
        t.cancel();
        let error = chat(
            ProviderKind::Ollama,
            Some("http://127.0.0.1:1"),
            None,
            "m",
            &conversation(),
            &t,
            &mut |_: &str| {},
        )
        .await
        .unwrap_err();
        assert_eq!(error, ProviderError::Cancelled);
    }

    #[tokio::test]
    async fn anthropic_streams_text_merges_usage_and_sends_its_headers() {
        let body = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":11,\"output_tokens\":1}}}\n\n",
            "event: ping\ndata: {\"type\":\"ping\"}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Ho\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"la\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":5}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        );
        let (base, seen) = serve(200, body.into()).await;
        let reply = chat(
            ProviderKind::Anthropic,
            Some(&format!("{base}/v1")),
            Some("sk-ant"),
            "claude-x",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
        )
        .await
        .unwrap();
        assert_eq!(reply.text, "Hola");
        assert_eq!(
            reply.usage,
            Some(TokenUsage {
                input_tokens: 11,
                output_tokens: 5
            })
        );
        let request = seen.lock().unwrap().clone();
        assert!(request.starts_with("POST /v1/messages "), "{request}");
        let lower = request.to_lowercase();
        assert!(
            lower.contains("x-api-key: sk-ant") && lower.contains("anthropic-version: 2023-06-01")
        );
        assert!(!lower.contains("authorization"));
        assert!(
            request.contains("\"system\":\"Sé breve.\"") && request.contains("\"max_tokens\":4096")
        );
        assert!(!request.contains("\"role\":\"system\""));
    }
}

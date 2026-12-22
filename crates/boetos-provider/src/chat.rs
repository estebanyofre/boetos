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
    models::{
        ANTHROPIC_VERSION, auth_header, classify, classify_plan, client, join, openai_only,
        validate,
    },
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

/// Qué pasó en una llamada de chat, para el registro y para distinguir las causas
/// de un fallo que el tipo de error por sí solo no distingue.
///
/// Solo guarda metadatos del protocolo (códigos fijos del proveedor, ya filtrados a
/// `[A-Za-z0-9_-]` y recortados); nunca texto de la conversación, claves ni cuerpos
/// remotos. Se llena aunque la llamada falle: el llamador la consulta tras el error.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatDiagnostic {
    /// Estado HTTP de la respuesta, si llegó a haberla.
    pub http_status: Option<u16>,
    /// Eventos SSE leídos hasta el final o hasta el fallo.
    pub events: u32,
    /// Último motivo de cierre informado (`finishReason`, `finish_reason`, `stop_reason`).
    pub finish_reason: Option<String>,
    /// Motivo de bloqueo del pedido (`promptFeedback.blockReason`).
    pub block_reason: Option<String>,
    /// Código de un error informado dentro del stream (`status`, `code` o `type`).
    pub stream_error: Option<String>,
    /// Hubo partes que no son texto (llamada a función/herramienta, razonamiento).
    pub non_text_parts: bool,
    /// Causa concreta cuando el resultado es `InvalidOutput`: `empty_reply`,
    /// `malformed_event`, `event_too_large` o `reply_too_large`.
    pub cause: Option<&'static str>,
}

impl std::fmt::Display for ChatDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let show = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".into());
        write!(
            f,
            "causa={} http={} eventos={} finish={} bloqueo={} error_stream={} partes_no_texto={}",
            self.cause.unwrap_or("-"),
            self.http_status
                .map_or_else(|| "-".to_owned(), |s| s.to_string()),
            self.events,
            show(&self.finish_reason),
            show(&self.block_reason),
            show(&self.stream_error),
            if self.non_text_parts { "si" } else { "no" },
        )
    }
}

/// Deja solo `[A-Za-z0-9_-]` y recorta: un código del proveedor es seguro de registrar,
/// cualquier otra cosa podría arrastrar contenido.
fn safe_code(value: &str) -> Option<String> {
    let code: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(48)
        .collect();
    (!code.is_empty()).then_some(code)
}

/// Texto o número de un campo de código, ya saneado.
fn code_of(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => safe_code(s),
        Value::Number(n) => safe_code(&n.to_string()),
        _ => None,
    }
}

/// Anota en `diag` lo que un evento dice sobre cómo termina la respuesta, sin tocar
/// el texto. Un evento ilegible se ignora aquí; `parse_event` es quien lo rechaza.
fn inspect(kind: ProviderKind, data: &[u8], diag: &mut ChatDiagnostic) {
    let Ok(json) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let error = &json["error"];
    if !error.is_null() || json["type"] == "error" {
        let error = if error.is_null() { &json } else { error };
        diag.stream_error = ["status", "code", "type"]
            .iter()
            .find_map(|k| code_of(&error[k]))
            .or_else(|| Some("unknown".into()));
    }
    match kind {
        ProviderKind::Anthropic => {
            if let Some(reason) = json["delta"]["stop_reason"].as_str().and_then(safe_code) {
                diag.finish_reason = Some(reason);
            }
            if json["content_block"]["type"] == "tool_use" {
                diag.non_text_parts = true;
            }
        }
        ProviderKind::Gemini => {
            if let Some(reason) = json["promptFeedback"]["blockReason"]
                .as_str()
                .and_then(safe_code)
            {
                diag.block_reason = Some(reason);
            }
            let candidate = &json["candidates"][0];
            if let Some(reason) = candidate["finishReason"].as_str().and_then(safe_code) {
                diag.finish_reason = Some(reason);
            }
            if let Some(parts) = candidate["content"]["parts"].as_array()
                && parts
                    .iter()
                    .any(|p| p.get("text").is_none() || p["thought"] == true)
            {
                diag.non_text_parts = true;
            }
        }
        _ => {
            let choice = &json["choices"][0];
            if let Some(reason) = choice["finish_reason"].as_str().and_then(safe_code) {
                diag.finish_reason = Some(reason);
            }
            let delta = &choice["delta"];
            if [
                "tool_calls",
                "function_call",
                "reasoning_content",
                "refusal",
            ]
            .iter()
            .any(|k| !delta[k].is_null() && delta[k] != "")
            {
                diag.non_text_parts = true;
            }
        }
    }
}

/// Clasifica una respuesta sin texto o con error interno según el diagnóstico.
///
/// Un bloqueo de contenido es `ContentRejected`; un error del stream es
/// `UsageLimited` (cuota/límite) o `ProviderUnavailable`; lo demás es `InvalidOutput`.
fn classify_stream(diag: &mut ChatDiagnostic) -> ProviderError {
    let blocked = diag.block_reason.is_some()
        || diag.finish_reason.as_deref().is_some_and(|r| {
            let r = r.to_ascii_uppercase();
            [
                "SAFETY",
                "PROHIBITED",
                "BLOCKLIST",
                "SPII",
                "RECITATION",
                "CONTENT_FILTER",
                "REFUSAL",
            ]
            .iter()
            .any(|b| r.contains(b))
        });
    if let Some(code) = diag.stream_error.as_deref() {
        let code = code.to_ascii_uppercase();
        return if [
            "RESOURCE_EXHAUSTED",
            "429",
            "RATE_LIMIT",
            "OVERLOADED",
            "QUOTA",
        ]
        .iter()
        .any(|l| code.contains(l))
        {
            ProviderError::UsageLimited {
                retry_after_secs: None,
            }
        } else {
            ProviderError::ProviderUnavailable
        };
    }
    if blocked {
        return ProviderError::ContentRejected;
    }
    diag.cause = Some("empty_reply");
    ProviderError::InvalidOutput
}

/// Cuerpo y URL de la petición según la familia.
fn request(
    kind: ProviderKind,
    base: &url::Url,
    model: &str,
    messages: &[ChatMessage],
    max_output_tokens: Option<u32>,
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
            let mut body = json!({"model": model, "messages": wire, "stream": true,
                                  "stream_options": {"include_usage": true}});
            if let Some(limit) = max_output_tokens {
                let field = if kind == ProviderKind::OpenAi {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                };
                body[field] = json!(limit);
            }
            Ok((join(base, path)?, body))
        }
        ProviderKind::ChatGpt => {
            // Esta vía no admite mensajes `system` ni tope de tokens de salida.
            let instructions: Vec<&str> = messages
                .iter()
                .filter(|m| m.role == ChatRole::System)
                .map(|m| m.content.as_str())
                .collect();
            let input: Vec<Value> = messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| json!({"role": m.role, "content": m.content}))
                .collect();
            let mut body = json!({"model": model, "input": input, "store": false, "stream": true});
            if !instructions.is_empty() {
                body["instructions"] = json!(instructions.join("\n\n"));
            }
            Ok((join(base, "/responses")?, body))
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
            if let Some(limit) = max_output_tokens {
                body["max_tokens"] = json!(limit);
            }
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
            if let Some(limit) = max_output_tokens {
                body["generationConfig"] = json!({"maxOutputTokens": limit});
            }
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

/// Qué aporta un evento de la Responses API.
#[derive(Default)]
struct ResponseEvent {
    fragment: Option<String>,
    usage: Option<TokenUsage>,
    completed: bool,
}

/// Lee un evento de la Responses API. Solo `response.completed` cierra bien una respuesta.
fn parse_response_event(
    data: &[u8],
    diag: &mut ChatDiagnostic,
) -> Result<ResponseEvent, ProviderError> {
    let json: Value = serde_json::from_slice(data).map_err(|_| ProviderError::InvalidOutput)?;
    let mut event = ResponseEvent::default();
    match json["type"].as_str() {
        Some("response.output_text.delta") => {
            event.fragment = json["delta"]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
        }
        Some("response.output_item.added") => {
            // El razonamiento es normal; lo que no se puede atender es una herramienta.
            if matches!(
                json["item"]["type"].as_str(),
                Some("function_call" | "custom_tool_call")
            ) {
                diag.non_text_parts = true;
            }
        }
        Some("response.completed") => {
            let usage = &json["response"]["usage"];
            event.completed = true;
            event.usage = usage.as_object().map(|_| TokenUsage {
                input_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
                output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
            });
            diag.finish_reason = Some("completed".into());
        }
        Some("response.incomplete") => {
            let reason = code_of(&json["response"]["incomplete_details"]["reason"]);
            let blocked = reason.as_deref() == Some("content_filter");
            diag.finish_reason = reason.or_else(|| Some("incomplete".into()));
            if blocked {
                return Err(ProviderError::ContentRejected);
            }
            diag.cause = Some("incomplete");
            return Err(ProviderError::InvalidOutput);
        }
        Some("response.failed" | "error") => {
            let error = if json["response"]["error"].is_null() {
                &json
            } else {
                &json["response"]["error"]
            };
            let error = if error["error"].is_null() {
                error
            } else {
                &error["error"]
            };
            diag.stream_error = code_of(&error["code"]).or_else(|| Some("unknown".into()));
            // Dentro del stream no hay estado HTTP: decide el código.
            return Err(classify_plan(
                reqwest::StatusCode::SERVICE_UNAVAILABLE,
                error["code"].as_str(),
            ));
        }
        _ => {}
    }
    Ok(event)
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
/// `AuthRequired`, `AccountNotEligible`, `UsageLimited`, `ProviderTimeout`, `ProviderUnavailable`,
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
    chat_diagnosed(
        kind,
        base_url,
        credential,
        model,
        messages,
        cancel,
        on_fragment,
        &mut ChatDiagnostic::default(),
    )
    .await
}

/// Igual que [`chat`], pero deja en `diag` lo que se pudo observar de la respuesta.
///
/// Existe para que el llamador registre *por qué* falló una llamada (bloqueo de
/// contenido, respuesta vacía, error dentro del stream…) sin que `ProviderError`
/// cambie. `diag` se reinicia al entrar y queda válido también tras un error.
///
/// # Errores
/// Los de [`chat`], con una clasificación más fina: un bloqueo informado por el
/// proveedor es `ContentRejected` y un error dentro del stream es `UsageLimited` o
/// `ProviderUnavailable`; `diag.cause` explica cada `InvalidOutput`.
#[allow(clippy::too_many_arguments)]
pub async fn chat_diagnosed(
    kind: ProviderKind,
    base_url: Option<&str>,
    credential: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    cancel: &CancellationToken,
    on_fragment: &mut (dyn for<'a> FnMut(&'a str) + Send),
    diag: &mut ChatDiagnostic,
) -> Result<ChatReply, ProviderError> {
    *diag = ChatDiagnostic::default();
    let result = run_chat(
        kind,
        base_url,
        credential,
        model,
        messages,
        cancel,
        on_fragment,
        diag,
        None,
    )
    .await;
    if matches!(result, Err(ProviderError::InvalidOutput)) && diag.cause.is_none() {
        diag.cause = Some("malformed_event");
    }
    result
}

/// Consulta sin entregar fragmentos, con un máximo de salida en tokens
/// mayor que cero. Devuelve el texto y el consumo real si el proveedor lo
/// informa; propaga los mismos errores de transporte y cancelación que [`chat`].
#[allow(clippy::too_many_arguments)]
pub async fn chat_bounded(
    kind: ProviderKind,
    base_url: Option<&str>,
    credential: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    cancel: &CancellationToken,
    max_output_tokens: u32,
) -> Result<ChatReply, ProviderError> {
    if max_output_tokens == 0 {
        return Err(ProviderError::InvalidConfiguration);
    }
    run_chat(
        kind,
        base_url,
        credential,
        model,
        messages,
        cancel,
        &mut |_| {},
        &mut ChatDiagnostic::default(),
        Some(max_output_tokens),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_chat(
    kind: ProviderKind,
    base_url: Option<&str>,
    credential: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    cancel: &CancellationToken,
    on_fragment: &mut (dyn for<'a> FnMut(&'a str) + Send),
    diag: &mut ChatDiagnostic,
    max_output_tokens: Option<u32>,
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
    openai_only(kind, &base, loopback)?;
    let credential = match credential {
        Some(c) if !c.is_empty() && !c.chars().any(char::is_whitespace) => Some(c),
        None if loopback
            && !matches!(
                kind,
                ProviderKind::Gemini | ProviderKind::Anthropic | ProviderKind::ChatGpt
            ) =>
        {
            None
        }
        _ => return Err(ProviderError::AuthRequired),
    };
    let (url, body) = request(kind, &base, model, messages, max_output_tokens)?;
    let mut builder = client(IDLE_TIMEOUT)?
        .post(url)
        .header("accept", "text/event-stream")
        .json(&body);
    if let Some(secret) = credential {
        let (name, value) = auth_header(kind, secret)?;
        builder = builder.header(name, value);
        if kind == ProviderKind::Anthropic {
            builder = builder.header("anthropic-version", ANTHROPIC_VERSION);
        }
    }
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
        sent = builder.send() => sent.map_err(|e| {
            if e.is_timeout() { ProviderError::ProviderTimeout } else { ProviderError::ProviderUnavailable }
        })?,
    };
    let status = response.status();
    diag.http_status = Some(status.as_u16());
    if !status.is_success() {
        // Se lee un tramo acotado para liberar la conexión; del cuerpo solo se usa el código.
        let retry = response.headers().get("retry-after").cloned();
        let mut drained = Vec::new();
        while drained.len() < MAX_ERROR_BODY_BYTES {
            match response.chunk().await {
                Ok(Some(c)) => drained.extend_from_slice(&c),
                _ => break,
            }
        }
        if kind == ProviderKind::ChatGpt {
            let json: Value = serde_json::from_slice(&drained).unwrap_or_default();
            diag.stream_error = code_of(&json["error"]["code"]);
            return Err(classify_plan(status, json["error"]["code"].as_str()));
        }
        return Err(classify(status, retry.as_ref()));
    }
    let mut decoder = SseDecoder::new();
    let (mut text, mut usage, mut done) = (String::new(), None::<TokenUsage>, false);
    let mut completed = false;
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
            let Some(event) = decoder.push(byte).inspect_err(|_| {
                diag.cause = Some("event_too_large");
            })?
            else {
                continue;
            };
            if event == b"[DONE]" {
                done = true;
                break;
            }
            diag.events += 1;
            let (fragment, counted) = if kind == ProviderKind::ChatGpt {
                let parsed = parse_response_event(&event, diag)?;
                done = parsed.completed;
                completed |= parsed.completed;
                (parsed.fragment, parsed.usage)
            } else {
                inspect(kind, &event, diag);
                parse_event(kind, &event).inspect_err(|error| {
                    if *error == ProviderError::InvalidOutput {
                        diag.cause = Some("malformed_event");
                    }
                })?
            };
            usage = match (usage, counted) {
                (Some(a), Some(b)) => Some(TokenUsage {
                    input_tokens: a.input_tokens.max(b.input_tokens),
                    output_tokens: a.output_tokens.max(b.output_tokens),
                }),
                (a, b) => b.or(a),
            };
            if let Some(fragment) = fragment {
                if text.len() + fragment.len() > MAX_REPLY_BYTES {
                    diag.cause = Some("reply_too_large");
                    return Err(ProviderError::InvalidOutput);
                }
                on_fragment(&fragment);
                text.push_str(&fragment);
            }
            if done {
                break;
            }
        }
    }
    // Un error informado dentro del stream invalida la respuesta aunque haya texto
    // parcial; sin texto, el motivo de cierre dice si fue un bloqueo o un vacío.
    if kind == ProviderKind::ChatGpt && !completed {
        return Err(ProviderError::ProviderUnavailable);
    }
    if text.is_empty() || diag.stream_error.is_some() {
        return Err(classify_stream(diag));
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

    async fn plan_call(
        status: u16,
        body: &str,
    ) -> (
        Result<ChatReply, ProviderError>,
        String,
        ChatDiagnostic,
        String,
    ) {
        let (base, seen) = serve(status, body.into()).await;
        let mut shown = String::new();
        let mut diag = ChatDiagnostic::default();
        let result = chat_diagnosed(
            ProviderKind::ChatGpt,
            Some(&base),
            Some("tok"),
            "gpt-x",
            &conversation(),
            &CancellationToken::new(),
            &mut |text: &str| shown.push_str(text),
            &mut diag,
        )
        .await;
        let request = seen.lock().unwrap().clone();
        (result, request, diag, shown)
    }

    const DELTA: &str = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hola\"}\n\n";

    #[tokio::test]
    async fn the_chatgpt_plan_uses_the_responses_api_without_unsupported_fields() {
        let body = format!(
            "{DELTA}data: {{\"type\":\"response.completed\",\"response\":{{\"usage\":{{\"input_tokens\":7,\"output_tokens\":2}}}}}}\n\n"
        );
        let (result, request, _, shown) = plan_call(200, &body).await;
        let reply = result.unwrap();
        assert_eq!((reply.text.as_str(), shown.as_str()), ("Hola", "Hola"));
        assert_eq!(
            reply.usage,
            Some(TokenUsage {
                input_tokens: 7,
                output_tokens: 2
            })
        );
        assert!(request.starts_with("POST /responses "), "{request}");
        assert!(request.to_lowercase().contains("authorization: bearer tok"));
        let sent: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(sent["instructions"], "Sé breve.");
        assert_eq!(sent["store"], false);
        assert_eq!(sent["stream"], true);
        assert_eq!(sent["input"].as_array().unwrap().len(), 3);
        assert_eq!(sent["input"][1]["role"], "assistant");
        let mut keys: Vec<&String> = sent.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["input", "instructions", "model", "store", "stream"]);
    }

    #[tokio::test]
    async fn a_token_limit_is_not_sent_to_the_chatgpt_plan() {
        let body =
            format!("{DELTA}data: {{\"type\":\"response.completed\",\"response\":{{}}}}\n\n");
        let (base, seen) = serve(200, body).await;
        chat_bounded(
            ProviderKind::ChatGpt,
            Some(&base),
            Some("tok"),
            "gpt-x",
            &conversation(),
            &CancellationToken::new(),
            50,
        )
        .await
        .unwrap();
        assert!(!seen.lock().unwrap().contains("max_"));
    }

    #[tokio::test]
    async fn only_a_completed_response_counts_as_success() {
        let limited = ProviderError::UsageLimited {
            retry_after_secs: None,
        };
        for (event, expected) in [
            ("", ProviderError::ProviderUnavailable),
            ("data: [DONE]\n\n", ProviderError::ProviderUnavailable),
            (
                "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\"}}}\n\n",
                limited,
            ),
            (
                "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
                ProviderError::InvalidOutput,
            ),
            (
                "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"content_filter\"}}}\n\n",
                ProviderError::ContentRejected,
            ),
            (
                "data: {\"type\":\"error\",\"code\":\"server_error\"}\n\n",
                ProviderError::ProviderUnavailable,
            ),
        ] {
            let (result, ..) = plan_call(200, &format!("{DELTA}{event}")).await;
            assert_eq!(result.unwrap_err(), expected, "{event}");
        }
    }

    #[tokio::test]
    async fn a_rejection_before_the_stream_keeps_only_its_code() {
        let (result, _, diag, _) = plan_call(
            403,
            r#"{"error":{"code":"subscription_sharing_user_not_eligible","message":"dato privado"}}"#,
        )
        .await;
        assert_eq!(result.unwrap_err(), ProviderError::AccountNotEligible);
        assert_eq!(
            diag.stream_error.as_deref(),
            Some("subscription_sharing_user_not_eligible")
        );
        assert!(!diag.to_string().contains("privado"));
        let (result, ..) = plan_call(503, r#"{"detail":"sin ruta"}"#).await;
        assert_eq!(result.unwrap_err(), ProviderError::ProviderUnavailable);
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

    /// Llama con `body` como stream y devuelve el error y el diagnóstico.
    async fn failing(
        kind: ProviderKind,
        base_path: &str,
        body: &str,
    ) -> (ProviderError, ChatDiagnostic) {
        let (base, _) = serve(200, body.into()).await;
        let mut diag = ChatDiagnostic::default();
        let error = chat_diagnosed(
            kind,
            Some(&format!("{base}{base_path}")),
            Some("k"),
            "m",
            &conversation(),
            &CancellationToken::new(),
            &mut |_: &str| {},
            &mut diag,
        )
        .await
        .unwrap_err();
        (error, diag)
    }

    #[tokio::test]
    async fn gemini_block_without_text_is_content_rejected() {
        let body = "data: {\"candidates\":[{\"finishReason\":\"SAFETY\"}]}\n\n";
        let (error, diag) = failing(ProviderKind::Gemini, "/v1beta", body).await;
        assert_eq!(error, ProviderError::ContentRejected);
        assert_eq!(diag.finish_reason.as_deref(), Some("SAFETY"));
        assert_eq!((diag.events, diag.http_status), (1, Some(200)));

        let body = "data: {\"promptFeedback\":{\"blockReason\":\"PROHIBITED_CONTENT\"}}\n\n";
        let (error, diag) = failing(ProviderKind::Gemini, "/v1beta", body).await;
        assert_eq!(error, ProviderError::ContentRejected);
        assert_eq!(diag.block_reason.as_deref(), Some("PROHIBITED_CONTENT"));
    }

    #[tokio::test]
    async fn function_call_without_text_is_an_empty_reply_with_the_reason() {
        let body = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"x\"}}]},",
            "\"finishReason\":\"MALFORMED_FUNCTION_CALL\"}]}\n\n"
        );
        let (error, diag) = failing(ProviderKind::Gemini, "/v1beta", body).await;
        assert_eq!(error, ProviderError::InvalidOutput);
        assert_eq!(diag.cause, Some("empty_reply"));
        assert!(diag.non_text_parts);
        assert_eq!(
            diag.finish_reason.as_deref(),
            Some("MALFORMED_FUNCTION_CALL")
        );
        let line = diag.to_string();
        assert!(
            line.contains("finish=MALFORMED_FUNCTION_CALL") && line.contains("partes_no_texto=si")
        );
    }

    #[tokio::test]
    async fn openai_reasoning_only_stream_is_an_empty_reply() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"pienso\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (error, diag) = failing(ProviderKind::Compatible, "", body).await;
        assert_eq!(error, ProviderError::InvalidOutput);
        assert_eq!(diag.cause, Some("empty_reply"));
        assert!(diag.non_text_parts);
        assert_eq!(diag.finish_reason.as_deref(), Some("stop"));
        assert!(!diag.to_string().contains("pienso"));
    }

    #[tokio::test]
    async fn errors_inside_the_stream_are_classified_by_their_code() {
        let body = "data: {\"error\":{\"code\":429,\"status\":\"RESOURCE_EXHAUSTED\",\"message\":\"secreto\"}}\n\n";
        let (error, diag) = failing(ProviderKind::Gemini, "/v1beta", body).await;
        assert_eq!(
            error,
            ProviderError::UsageLimited {
                retry_after_secs: None
            }
        );
        assert_eq!(diag.stream_error.as_deref(), Some("RESOURCE_EXHAUSTED"));
        assert!(!diag.to_string().contains("secreto"));

        // Con texto parcial previo el error también invalida la respuesta.
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Ho\"}}]}\n\n",
            "data: {\"error\":{\"type\":\"server_error\"}}\n\n",
            "data: [DONE]\n\n"
        );
        let (error, diag) = failing(ProviderKind::Compatible, "", body).await;
        assert_eq!(error, ProviderError::ProviderUnavailable);
        assert_eq!(diag.stream_error.as_deref(), Some("server_error"));
    }

    #[tokio::test]
    async fn malformed_event_records_its_cause() {
        let (error, diag) = failing(ProviderKind::Compatible, "", "data: no-json\n\n").await;
        assert_eq!(error, ProviderError::InvalidOutput);
        assert_eq!(diag.cause, Some("malformed_event"));
    }

    #[test]
    fn provider_codes_are_sanitized_before_logging() {
        assert_eq!(safe_code("SAFE TY\n{x}").as_deref(), Some("SAFETYx"));
        assert_eq!(safe_code("¿?"), None);
        assert_eq!(safe_code(&"A".repeat(200)).unwrap().len(), 48);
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

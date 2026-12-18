use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use reqwest::{
    Client, Response, StatusCode,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER},
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Host, Url};

use crate::{
    AttemptMetadata, CancellationToken, Destination, DraftBuffer, GenerationParams, ModelProvider,
    OutputMode, PROMPT_VERSION, ProviderError, ProviderInfo, ReviewDraft, ReviewInput, TokenUsage,
    check_cancel, judge,
    judge::{JUDGE_PROMPT_VERSION, JudgeInput, JudgeProvider},
    prompt,
    sse::SseDecoder,
};

const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

/// Settings for a streaming OpenAI Chat Completions endpoint.
pub struct OpenAiConfig {
    /// Complete endpoint URL, without query, fragment or credentials.
    pub endpoint: String,
    /// Stable non-secret provider identifier for attempt records.
    pub provider_id: String,
    /// Model identifier understood by the selected endpoint.
    pub model: String,
    /// Context window configured for this model, in tokens.
    pub context_window: u32,
    /// JSON Schema or prompt-only JSON, explicitly selected by the host.
    pub output_mode: OutputMode,
    /// Maximum completion tokens requested from the endpoint.
    pub max_completion_tokens: u32,
    /// Whether to request OpenAI-style token usage events.
    pub include_usage: bool,
    /// Timeout for connection and streaming reads without data.
    pub idle_timeout: Duration,
}

impl OpenAiConfig {
    /// Defaults for the official Chat Completions endpoint; no model is selected implicitly.
    pub fn openai(model: impl Into<String>, context_window: u32) -> Self {
        Self {
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            provider_id: "openai".into(),
            model: model.into(),
            context_window,
            output_mode: OutputMode::JsonSchema,
            max_completion_tokens: 4096,
            include_usage: true,
            idle_timeout: Duration::from_secs(30),
        }
    }

    /// Defaults for a local Ollama server. It reaches the same adapter through
    /// its OpenAI-compatible endpoint on loopback: no credential is sent and
    /// JSON is requested in the prompt (`JsonText`), because Ollama does not
    /// accept `json_schema` on this route. Switching local/cloud changes only
    /// this preset; the interface stays the same.
    pub fn ollama(model: impl Into<String>, context_window: u32) -> Self {
        Self {
            endpoint: "http://127.0.0.1:11434/v1/chat/completions".into(),
            provider_id: "ollama".into(),
            model: model.into(),
            context_window,
            output_mode: OutputMode::JsonText,
            max_completion_tokens: 4096,
            include_usage: true,
            idle_timeout: Duration::from_secs(30),
        }
    }
}

/// A cancellable HTTP adapter. Redirects, automatic retry and ambient proxies are disabled.
pub struct OpenAiCompatible {
    client: Client,
    endpoint: Url,
    bearer: Option<HeaderValue>,
    info: ProviderInfo,
    params: GenerationParams,
    schema: serde_json::Map<String, Value>,
    judge_schema: serde_json::Map<String, Value>,
}

impl OpenAiCompatible {
    /// Build an adapter for the configured endpoint. Obtain any bearer credential
    /// through the host's credential store before calling this constructor.
    ///
    /// Remote calls require HTTPS and a bearer credential; tests and local servers
    /// can use literal loopback addresses with no credential. No network is used here.
    pub fn new(config: OpenAiConfig, bearer: Option<&str>) -> Result<Self, ProviderError> {
        if config.provider_id.trim().is_empty()
            || config.model.trim().is_empty()
            || config.max_completion_tokens == 0
            || config.max_completion_tokens >= config.context_window
            || config.idle_timeout.is_zero()
        {
            return Err(ProviderError::InvalidConfiguration);
        }
        let endpoint =
            Url::parse(&config.endpoint).map_err(|_| ProviderError::InvalidConfiguration)?;
        if !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(ProviderError::InvalidConfiguration);
        }
        let loopback = match endpoint.host() {
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            _ => false,
        };
        let destination = match (endpoint.scheme(), loopback) {
            ("http" | "https", true) => Destination::Loopback(endpoint.to_string()),
            ("https", false) if endpoint.has_host() => Destination::Remote(endpoint.to_string()),
            _ => return Err(ProviderError::InvalidConfiguration),
        };
        let bearer = match bearer {
            Some(secret) if !secret.is_empty() && !secret.chars().any(char::is_whitespace) => {
                let mut value = HeaderValue::from_str(&format!("Bearer {secret}"))
                    .map_err(|_| ProviderError::AuthRequired)?;
                value.set_sensitive(true);
                Some(value)
            }
            None if loopback => None,
            _ => return Err(ProviderError::AuthRequired),
        };
        let client = Client::builder()
            .tls_backend_rustls()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(config.idle_timeout)
            .read_timeout(config.idle_timeout)
            .build()
            .map_err(|_| ProviderError::InvalidConfiguration)?;
        // Validate the bundled schema here so a broken build fails before any attempt.
        let parse = |text: &str| -> Result<serde_json::Map<String, Value>, ProviderError> {
            let mut schema: serde_json::Map<String, Value> =
                serde_json::from_str(text).map_err(|_| ProviderError::InvalidConfiguration)?;
            schema.remove("$schema");
            Ok(schema)
        };
        let schema = parse(prompt::SCHEMA)?;
        let judge_schema = parse(judge::SCHEMA)?;
        let params = GenerationParams {
            output_mode: config.output_mode,
            max_completion_tokens: config.max_completion_tokens,
            include_usage: config.include_usage,
        };
        Ok(Self {
            client,
            endpoint,
            bearer,
            info: ProviderInfo {
                destination,
                context_window: config.context_window,
                streaming: true,
                native_json_schema: params.output_mode == OutputMode::JsonSchema,
                metadata: AttemptMetadata {
                    provider: config.provider_id,
                    model: config.model,
                    prompt_version: PROMPT_VERSION.into(),
                    params: Some(params.clone()),
                },
            },
            params,
            schema,
            judge_schema,
        })
    }

    /// Metadata of judge calls: same endpoint, model and parameters, judge prompt.
    fn judge_metadata(&self) -> AttemptMetadata {
        AttemptMetadata {
            prompt_version: JUDGE_PROMPT_VERSION.into(),
            ..self.info.metadata.clone()
        }
    }

    /// One streamed call. The prompt (`messages`) and the structured-output
    /// contract (`schema_name`, `schema`) are the only things that differ
    /// between a review and a judgement; transport and parsing are shared.
    async fn run(
        &self,
        call: Call<'_>,
        cancel: &CancellationToken,
        on_fragment: &mut (dyn for<'fragment> FnMut(&'fragment str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        let Call {
            messages,
            schema_name,
            schema,
            metadata,
        } = call;
        let started = Instant::now();
        let mut body = json!({
            "model": self.info.metadata.model,
            "messages": messages,
            "stream": true,
            "store": false,
            "max_completion_tokens": self.params.max_completion_tokens,
        });
        if self.params.include_usage {
            body["stream_options"] = json!({ "include_usage": true });
        }
        if self.params.output_mode == OutputMode::JsonSchema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": { "name": schema_name, "strict": true, "schema": schema },
            });
        }
        let mut request = self
            .client
            .post(self.endpoint.clone())
            .header(ACCEPT, "text/event-stream");
        if let Some(bearer) = &self.bearer {
            request = request.header(AUTHORIZATION, bearer.clone());
        }
        check_cancel(cancel)?;
        let mut response = request.json(&body).send().await.map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(classify_http(response).await);
        }
        if !response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
        {
            return Err(read_api_error(&mut response)
                .await
                .unwrap_or(ProviderError::InvalidOutput));
        }
        let mut decoder = SseDecoder::new();
        let mut draft = DraftBuffer::default();
        let mut usage = None;
        let mut stopped = false;
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            check_cancel(cancel)?;
            for byte in chunk {
                let Some(event) = decoder.push(byte)? else {
                    continue;
                };
                check_cancel(cancel)?;
                if event == b"[DONE]" {
                    if !stopped {
                        return Err(ProviderError::InvalidOutput);
                    }
                    return draft.finish(&metadata, Some(started), usage);
                }
                let chunk: ChatChunk =
                    serde_json::from_slice(&event).map_err(|_| ProviderError::InvalidOutput)?;
                if let Some(error) = chunk.error {
                    return Err(error
                        .classify()
                        .unwrap_or(ProviderError::ProviderUnavailable));
                }
                let choices = chunk.choices.ok_or(ProviderError::InvalidOutput)?;
                if let Some(counts) = chunk.usage.and_then(WireUsage::counts) {
                    usage = Some(counts);
                }
                for choice in choices {
                    if choice.index != 0 || stopped {
                        return Err(ProviderError::InvalidOutput);
                    }
                    if choice
                        .delta
                        .refusal
                        .as_ref()
                        .is_some_and(|text| !text.is_empty())
                        || choice.finish_reason.as_deref() == Some("content_filter")
                    {
                        return Err(ProviderError::ContentRejected);
                    }
                    if choice.delta.tool_calls.is_some() || choice.delta.function_call.is_some() {
                        return Err(ProviderError::InvalidOutput);
                    }
                    match choice.finish_reason.as_deref() {
                        Some("stop") => stopped = true,
                        None => {}
                        _ => return Err(ProviderError::InvalidOutput),
                    }
                    if let Some(fragment) = choice.delta.content {
                        draft.push(&fragment, Some(started), on_fragment)?;
                        check_cancel(cancel)?;
                    }
                }
            }
        }
        // A clean close after `finish_reason: stop` is a complete response even
        // when the server omits `[DONE]`. A stream cut before `stop` is not.
        if stopped {
            return draft.finish(&metadata, Some(started), usage);
        }
        Err(ProviderError::ProviderUnavailable)
    }
}

/// What distinguishes one kind of call from another.
struct Call<'a> {
    messages: Value,
    schema_name: &'a str,
    schema: &'a serde_json::Map<String, Value>,
    metadata: AttemptMetadata,
}

#[async_trait]
impl JudgeProvider for OpenAiCompatible {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn judge(
        &self,
        input: JudgeInput<'_>,
        cancel: &CancellationToken,
    ) -> Result<ReviewDraft, ProviderError> {
        let call = Call {
            messages: judge::messages(input),
            schema_name: judge::SCHEMA_NAME,
            schema: &self.judge_schema,
            metadata: self.judge_metadata(),
        };
        let mut discard = |_: &str| {};
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ProviderError::Cancelled),
            result = self.run(call, cancel, &mut discard) => result,
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatible {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn review(
        &self,
        input: ReviewInput<'_>,
        cancel: &CancellationToken,
        on_fragment: &mut (dyn for<'fragment> FnMut(&'fragment str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        let call = Call {
            messages: prompt::messages(input),
            schema_name: "diff_summary_v1",
            schema: &self.schema,
            metadata: self.info.metadata.clone(),
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(ProviderError::Cancelled),
            result = self.run(call, cancel, on_fragment) => result,
        }
    }
}

fn transport_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::ProviderTimeout
    } else {
        ProviderError::ProviderUnavailable
    }
}

async fn classify_http(mut response: Response) -> ProviderError {
    match response.status() {
        StatusCode::UNAUTHORIZED => ProviderError::AuthRequired,
        StatusCode::TOO_MANY_REQUESTS => ProviderError::UsageLimited {
            retry_after_secs: response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|header| header.to_str().ok())
                .and_then(retry_after_secs),
        },
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => ProviderError::ProviderTimeout,
        StatusCode::PAYLOAD_TOO_LARGE => ProviderError::ContextExceeded,
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => ProviderError::ContentRejected,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY | StatusCode::FORBIDDEN => {
            let fallback = if response.status() == StatusCode::FORBIDDEN {
                ProviderError::AuthRequired
            } else {
                ProviderError::InvalidConfiguration
            };
            read_api_error(&mut response).await.unwrap_or(fallback)
        }
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
            ProviderError::InvalidConfiguration
        }
        _ => ProviderError::ProviderUnavailable,
    }
}

fn retry_after_secs(header: &str) -> Option<u64> {
    let header = header.trim();
    header.parse().ok().or_else(|| {
        let time = httpdate::parse_http_date(header).ok()?;
        let remaining = time.duration_since(SystemTime::now()).unwrap_or_default();
        Some(remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0))
    })
}

async fn read_api_error(response: &mut Response) -> Option<ProviderError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_ERROR_BODY_BYTES - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    let envelope: ErrorEnvelope = serde_json::from_slice(&body).ok()?;
    envelope.error.classify()
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: WireError,
}

#[derive(Deserialize)]
struct WireError {
    code: Option<Value>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

impl WireError {
    fn classify(&self) -> Option<ProviderError> {
        let labels = [
            self.code.as_ref().and_then(Value::as_str),
            self.kind.as_deref(),
        ];
        labels.into_iter().flatten().find_map(|label| match label {
            "context_length_exceeded" | "context_window_exceeded" => {
                Some(ProviderError::ContextExceeded)
            }
            "content_filter" | "content_policy_violation" => Some(ProviderError::ContentRejected),
            "invalid_api_key" | "authentication_error" => Some(ProviderError::AuthRequired),
            "rate_limit_exceeded" | "insufficient_quota" => Some(ProviderError::UsageLimited {
                retry_after_secs: None,
            }),
            _ => None,
        })
    }
}

#[derive(Deserialize)]
struct ChatChunk {
    choices: Option<Vec<Choice>>,
    usage: Option<WireUsage>,
    error: Option<WireError>,
}

#[derive(Deserialize)]
struct Choice {
    index: u32,
    #[serde(default)]
    delta: Delta,
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct Delta {
    content: Option<String>,
    refusal: Option<String>,
    tool_calls: Option<Value>,
    function_call: Option<Value>,
}

#[derive(Deserialize)]
struct WireUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

impl WireUsage {
    fn counts(self) -> Option<TokenUsage> {
        Some(TokenUsage {
            input_tokens: self.prompt_tokens?,
            output_tokens: self.completion_tokens?,
        })
    }
}

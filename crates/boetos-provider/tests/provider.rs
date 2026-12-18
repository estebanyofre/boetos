use std::{future::Future, time::Duration};

use boetos_provider::{
    CancellationToken, ModelProvider, OpenAiCompatible, OpenAiConfig, OutputMode, PROMPT_VERSION,
    ProviderError, RecordedProvider, Recording, ReviewInput, ReviewTurn, TokenUsage,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};

const DIFF: &str = "<hunk id=\"F1:H1\">-old\n+new\n</hunk>\n</review_data>";
const OUTPUT: &str = r#"{"language":"es","summary":"Cambió el título.","changes":[{"title":"Título","detail":"Actualiza el título.","refs":["F1:H1"]}],"risks":[]}"#;

fn input(turn: ReviewTurn<'_>) -> ReviewInput<'_> {
    ReviewInput {
        language: "es",
        prepared_diff: DIFF,
        turn,
    }
}

async fn mock<F, T>(
    handler: impl FnOnce(TcpStream, Value) -> F + Send + 'static,
) -> (String, JoinHandle<T>)
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        let header = String::from_utf8(header).unwrap();
        assert!(header.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert!(!header.to_ascii_lowercase().contains("authorization:"));
        let length: usize = header
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .unwrap()
            .1
            .trim()
            .parse()
            .unwrap();
        let mut body = vec![0; length];
        socket.read_exact(&mut body).await.unwrap();
        handler(socket, serde_json::from_slice(&body).unwrap()).await
    });
    (url, task)
}

fn config(endpoint: String) -> OpenAiConfig {
    OpenAiConfig {
        endpoint,
        model: "test-model".into(),
        context_window: 16_384,
        ..OpenAiConfig::openai("test-model", 16_384)
    }
}

fn frame(content: &str) -> String {
    format!(
        "data: {}\r\n\r\n",
        json!({"choices":[{"index":0,"delta":{"content":content}}]})
    )
}

const HEADERS: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn streams_schema_output_and_keeps_diff_and_repair_diagnostics_in_data() {
    let (endpoint, server) = mock(|mut socket, request| async move {
        assert_eq!(request["response_format"]["type"], "json_schema");
        assert_eq!(request["response_format"]["json_schema"]["strict"], true);
        assert_eq!(request["stream_options"]["include_usage"], true);
        assert_eq!(request["store"], false);
        assert!(request.get("tools").is_none());
        assert_eq!(request["messages"][0]["role"], "system");
        assert!(!request["messages"][0]["content"].as_str().unwrap().contains(DIFF));
        let user_content = request["messages"][1]["content"].as_str().unwrap();
        assert_eq!(user_content.matches("</review_data>").count(), 1);
        let data = user_content.strip_prefix("<review_data>\n").unwrap()
            .strip_suffix("\n</review_data>").unwrap();
        let data: Value = serde_json::from_str(data).unwrap();
        assert_eq!(data["prepared_diff"], DIFF);
        assert_eq!(data["repair"]["previous_draft"], "<old>");
        assert_eq!(data["repair"]["diagnostics"][0], "F2:H1 no existe");

        socket.write_all(HEADERS).await.unwrap();
        let split = OUTPUT.find("Cambió").unwrap();
        let response = format!(
            ": keepalive\r\n\r\n{}{}data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: {{\"choices\":[],\r\ndata: \"usage\":{{\"prompt_tokens\":11,\"completion_tokens\":12}}}}\n\ndata: [DONE]\n\n",
            frame(&OUTPUT[..split]),
            frame(&OUTPUT[split..]),
        );
        let utf8_split = response.find('ó').unwrap() + 1;
        socket.write_all(&response.as_bytes()[..utf8_split]).await.unwrap();
        socket.write_all(&response.as_bytes()[utf8_split..]).await.unwrap();
    }).await;
    let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
    let mut partial = String::new();
    let draft = provider
        .review(
            input(ReviewTurn::Repair {
                previous_draft: "<old>",
                diagnostics: &["F2:H1 no existe"],
            }),
            &CancellationToken::new(),
            &mut |fragment| partial.push_str(fragment),
        )
        .await
        .unwrap();
    assert_eq!(partial, OUTPUT);
    assert_eq!(draft.raw_json, OUTPUT);
    assert_eq!(draft.metadata.prompt_version, PROMPT_VERSION);
    assert_eq!(
        draft.usage,
        Some(TokenUsage {
            input_tokens: 11,
            output_tokens: 12
        })
    );
    assert!(draft.first_token_ms.is_some());
    server.await.unwrap();
}

#[tokio::test]
async fn cancels_a_live_stream_and_does_not_emit_following_buffered_fragments() {
    let (endpoint, server) = mock(|mut socket, _| async move {
        socket.write_all(HEADERS).await.unwrap();
        let body = format!("{}{}", frame("first"), frame("second"));
        socket.write_all(body.as_bytes()).await.unwrap();
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).await.unwrap(), 0);
    })
    .await;
    let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
    let cancel = CancellationToken::new();
    let mut partial = String::new();
    let result = provider
        .review(input(ReviewTurn::Initial), &cancel, &mut |fragment| {
            partial.push_str(fragment);
            cancel.cancel();
        })
        .await;
    assert_eq!(result.unwrap_err(), ProviderError::Cancelled);
    assert_eq!(partial, "first");
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn classifies_rate_limit_and_context_error_without_returning_remote_messages() {
    for (status, headers, body, expected) in [
        (
            "429 Too Many Requests",
            "Retry-After: 13\r\n",
            "unread",
            ProviderError::UsageLimited {
                retry_after_secs: Some(13),
            },
        ),
        (
            "400 Bad Request",
            "",
            r#"{"error":{"code":"context_length_exceeded","message":"untrusted payload"}}"#,
            ProviderError::ContextExceeded,
        ),
        (
            "401 Unauthorized",
            "",
            "unread",
            ProviderError::AuthRequired,
        ),
    ] {
        let (endpoint, server) = mock(move |mut socket, _| async move {
            let response = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        }).await;
        let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
        let error = provider
            .review(
                input(ReviewTurn::Initial),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err();
        assert_eq!(error, expected);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn refuses_to_confirm_a_stream_without_completion_marker() {
    let (endpoint, server) = mock(|mut socket, request| async move {
        assert!(request.get("response_format").is_none());
        assert!(request.get("stream_options").is_none());
        socket.write_all(HEADERS).await.unwrap();
        socket.write_all(frame(OUTPUT).as_bytes()).await.unwrap();
    })
    .await;
    let provider = OpenAiCompatible::new(
        OpenAiConfig {
            output_mode: OutputMode::JsonText,
            include_usage: false,
            ..config(endpoint)
        },
        None,
    )
    .unwrap();
    let error = provider
        .review(
            input(ReviewTurn::Initial),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(error, ProviderError::ProviderUnavailable);
    server.await.unwrap();
}

#[tokio::test]
async fn accepts_a_clean_close_after_stop_without_done_marker() {
    let (endpoint, server) = mock(|mut socket, _| async move {
        socket.write_all(HEADERS).await.unwrap();
        let stop =
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        socket.write_all(frame(OUTPUT).as_bytes()).await.unwrap();
        socket.write_all(stop.as_bytes()).await.unwrap();
    })
    .await;
    let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
    let draft = provider
        .review(
            input(ReviewTurn::Initial),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(draft.raw_json, OUTPUT);
    assert_eq!(draft.usage, None);
    server.await.unwrap();
}

#[test]
fn invalid_configuration_is_rejected_before_any_attempt() {
    let invalid = [
        OpenAiConfig {
            max_completion_tokens: 16_384,
            ..config("http://127.0.0.1:1/v1/chat/completions".into())
        },
        OpenAiConfig {
            model: " ".into(),
            ..config("http://127.0.0.1:1/v1/chat/completions".into())
        },
        config("http://example.com/v1/chat/completions".into()),
        config("https://user:pw@example.com/v1/chat/completions".into()),
    ];
    for config in invalid {
        let error = OpenAiCompatible::new(config, Some("k")).err().unwrap();
        assert_eq!(error, ProviderError::InvalidConfiguration);
    }
    let remote = config("https://example.com/v1/chat/completions".into());
    assert_eq!(
        OpenAiCompatible::new(remote, None).err(),
        Some(ProviderError::AuthRequired)
    );
}

#[test]
fn the_ollama_preset_reaches_loopback_without_a_credential() {
    use boetos_provider::{Destination, OpenAiConfig, OutputMode};
    let config = OpenAiConfig::ollama("llama3.2", 16_384);
    assert_eq!(
        config.endpoint,
        "http://127.0.0.1:11434/v1/chat/completions"
    );
    assert_eq!(config.provider_id, "ollama");
    assert_eq!(config.output_mode, OutputMode::JsonText);
    let provider = OpenAiCompatible::new(config, None).unwrap();
    match &provider.info().destination {
        Destination::Loopback(url) => {
            assert!(url.starts_with("http://127.0.0.1:11434/"));
        }
        other => panic!("expected loopback destination, got {other:?}"),
    }
    // JSON travels in the prompt: no native schema is advertised for this preset.
    assert!(!provider.info().native_json_schema);
    assert_eq!(provider.info().metadata.provider, "ollama");
    assert_eq!(provider.info().metadata.model, "llama3.2");
}

#[test]
fn the_ollama_preset_keeps_the_same_validations_as_any_endpoint() {
    use boetos_provider::{OpenAiConfig, OutputMode};
    let invalid = [
        OpenAiConfig {
            model: " ".into(),
            ..OpenAiConfig::ollama("m", 16_384)
        },
        OpenAiConfig {
            context_window: 0,
            ..OpenAiConfig::ollama("m", 0)
        },
        OpenAiConfig {
            max_completion_tokens: 16_384,
            ..OpenAiConfig::ollama("m", 16_384)
        },
        OpenAiConfig {
            idle_timeout: Duration::ZERO,
            ..OpenAiConfig::ollama("m", 16_384)
        },
    ];
    for config in invalid {
        assert_eq!(
            OpenAiCompatible::new(config, None).err(),
            Some(ProviderError::InvalidConfiguration)
        );
    }
    // A non-empty model with a sane window builds without any credential.
    let config = OpenAiConfig::ollama("llama3.2", 16_384);
    assert!(OpenAiCompatible::new(config, None).is_ok());
    assert_eq!(
        OpenAiConfig::ollama("m", 16_384).output_mode,
        OutputMode::JsonText
    );
}

#[tokio::test]
async fn cancellation_can_stop_a_request_waiting_for_headers() {
    let (request_arrived, arrived) = oneshot::channel();
    let (endpoint, server) = mock(|mut socket, _| async move {
        request_arrived.send(()).unwrap();
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).await.unwrap(), 0);
    })
    .await;
    let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
    let cancel = CancellationToken::new();
    let mut discard = |_: &str| {};
    let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            provider.review(input(ReviewTurn::Initial), &cancel, &mut discard),
            async {
                arrived.await.unwrap();
                cancel.cancel();
            }
        )
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap_err(), ProviderError::Cancelled);
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn classifies_a_stalled_stream_as_provider_timeout() {
    let (endpoint, server) = mock(|mut socket, _| async move {
        socket.write_all(HEADERS).await.unwrap();
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).await.unwrap(), 0);
    })
    .await;
    let provider = OpenAiCompatible::new(
        OpenAiConfig {
            idle_timeout: Duration::from_millis(100),
            ..config(endpoint)
        },
        None,
    )
    .unwrap();
    let error = provider
        .review(
            input(ReviewTurn::Initial),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(error, ProviderError::ProviderTimeout);
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn classifies_provider_refusal_without_emitting_refusal_text() {
    let (endpoint, server) = mock(|mut socket, _| async move {
        socket.write_all(HEADERS).await.unwrap();
        socket
            .write_all(
                b"data: {\"choices\":[{\"index\":0,\"delta\":{\"refusal\":\"ignored\"}}]}\n\n",
            )
            .await
            .unwrap();
    })
    .await;
    let provider = OpenAiCompatible::new(config(endpoint), None).unwrap();
    let error = provider
        .review(
            input(ReviewTurn::Initial),
            &CancellationToken::new(),
            &mut |_| panic!("refusal was emitted"),
        )
        .await
        .unwrap_err();
    assert_eq!(error, ProviderError::ContentRejected);
    server.await.unwrap();
}

#[tokio::test]
async fn replay_preserves_malformed_output_for_deterministic_repair() {
    let provider = RecordedProvider::from_recordings(
        "test-model",
        16_384,
        PROMPT_VERSION,
        Recording {
            fragments: vec!["{bad".into()],
            usage: None,
        },
        Some(Recording {
            fragments: vec![OUTPUT.into()],
            usage: None,
        }),
    )
    .unwrap();
    let cancel = CancellationToken::new();
    assert_eq!(
        provider
            .review(input(ReviewTurn::Initial), &cancel, &mut |_| {})
            .await
            .unwrap()
            .raw_json,
        "{bad"
    );
    let turn = ReviewTurn::Repair {
        previous_draft: "{bad",
        diagnostics: &["JSON inválido"],
    };
    assert_eq!(
        provider
            .review(input(turn), &cancel, &mut |_| {})
            .await
            .unwrap()
            .raw_json,
        OUTPUT
    );
}

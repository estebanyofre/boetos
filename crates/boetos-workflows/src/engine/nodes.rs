//! Nodos simples: los que reciben parámetros ya evaluados, hacen una cosa y
//! devuelven una salida. Los nodos de control (`flow.*`) viven en `exec`.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    sync::Arc,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, oneshot};

use super::{
    exec::{Ctx, RunShared},
    files,
    host::{HttpRequest, LlmFailure, LlmRequest, check_domain},
    store::TokenRequest,
    util,
};
use crate::{engine::Inner, model::Workflow};

/// Tope de caracteres que `clipboard.read` deja en la traza.
const MAX_CLIPBOARD_CHARS: usize = 100_000;

/// Lo que un nodo necesita saber del run que lo ejecuta.
pub(super) struct Env<'a> {
    pub inner: &'a Inner,
    pub shared: &'a RunShared,
    pub def: &'a Workflow,
}

/// Resultado de un nodo simple.
pub(super) struct Done {
    pub output: Value,
    pub tokens: u64,
    /// La salida viene de una fuente no confiable.
    pub untrusted: bool,
    pub note: Option<String>,
}

impl Done {
    fn of(output: Value) -> Self {
        Self {
            output,
            tokens: 0,
            untrusted: false,
            note: None,
        }
    }

    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

fn text<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn need<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    text(params, key).ok_or_else(|| format!("falta el parámetro de texto `{key}`"))
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Ejecuta un nodo simple. `key` es la clave de idempotencia del intento.
///
/// # Errores
/// Texto para la persona: llega tal cual al historial del run.
pub(super) async fn run(
    env: &Env<'_>,
    kind: &str,
    params: &Value,
    ctx: &mut Ctx,
    key: &str,
) -> Result<Done, String> {
    match kind {
        "const" => Ok(Done::of(
            params.get("value").cloned().unwrap_or(Value::Null),
        )),
        "param" => {
            let name = need(params, "name")?;
            let value = ctx
                .inputs
                .get(name)
                .cloned()
                .or_else(|| params.get("default").cloned())
                .unwrap_or(Value::Null);
            Ok(Done::of(value))
        }
        "var.set" => {
            let name = need(params, "name")?;
            let value = params.get("value").cloned().unwrap_or(Value::Null);
            ctx.vars.insert(name.to_owned(), value.clone());
            Ok(Done::of(value))
        }
        "var.get" => {
            let name = need(params, "name")?;
            Ok(Done::of(ctx.vars.get(name).cloned().unwrap_or(Value::Null)))
        }
        "state.get" => {
            let key = need(params, "key")?;
            let value = ctx
                .state
                .get(key)
                .cloned()
                .or_else(|| params.get("default").cloned())
                .unwrap_or(Value::Null);
            Ok(Done::of(value))
        }
        "state.set" => {
            let name = need(params, "key")?;
            let value = params.get("value").cloned().unwrap_or(Value::Null);
            if value.to_string().len() > util::MAX_STATE_BYTES {
                return Err(format!(
                    "el valor de `{name}` supera los {} KiB permitidos",
                    util::MAX_STATE_BYTES / 1024
                ));
            }
            if env.shared.dry {
                ctx.state.insert(name.to_owned(), value.clone());
                return Ok(Done::of(value).note("en seco: el estado no se guardó"));
            }
            env.inner
                .runs
                .state_set(&env.def.id, name, &value, super::now_secs())
                .await
                .map_err(|error| format!("no se pudo guardar el estado: {error}"))?;
            ctx.state.insert(name.to_owned(), value.clone());
            Ok(Done::of(value))
        }
        "data.dedupe" => dedupe_node(env, params, ctx).await,
        "data.diff" => Ok(Done::of(diff(params))),
        "json.build" => Ok(Done::of(
            params.get("template").cloned().unwrap_or(Value::Null),
        )),
        "json.parse" => {
            let source = need(params, "text")?;
            serde_json::from_str(source)
                .map(Done::of)
                .map_err(|error| format!("el texto no es JSON: {error}"))
        }
        "json.path" => {
            let pointer = need(params, "pointer")?;
            let input = params.get("input").unwrap_or(&Value::Null);
            Ok(Done::of(
                input.pointer(pointer).cloned().unwrap_or(Value::Null),
            ))
        }
        "json.merge" => {
            let base = params.get("base").unwrap_or(&Value::Null);
            let patch = params.get("patch").unwrap_or(&Value::Null);
            let deep = params.get("deep").and_then(Value::as_bool).unwrap_or(false);
            Ok(Done::of(util::merge(base, patch, deep)))
        }
        "json.validate" => {
            let schema = params.get("schema").ok_or("falta `schema`")?;
            let value = params.get("value").unwrap_or(&Value::Null);
            let validator = jsonschema::validator_for(schema)
                .map_err(|error| format!("el esquema no es válido: {error}"))?;
            let errors: Vec<String> = validator
                .iter_errors(value)
                .map(|error| error.to_string())
                .collect();
            Ok(Done::of(
                json!({"valid": errors.is_empty(), "errors": errors}),
            ))
        }
        "text.template" => Ok(Done::of(Value::String(as_text(
            params.get("template").unwrap_or(&Value::Null),
        )))),
        "text.regex" => regex_node(params),
        "date.now" => {
            let now = match text(params, "tz") {
                Some("utc") => chrono::Utc::now().to_rfc3339(),
                _ => chrono::Local::now().to_rfc3339(),
            };
            Ok(Done::of(Value::String(now)))
        }
        "date.format" => {
            let value = need(params, "value")?;
            let format = need(params, "format")?;
            let moment = chrono::DateTime::parse_from_rfc3339(value)
                .map_err(|error| format!("`{value}` no es una fecha ISO 8601: {error}"))?;
            let mut out = String::new();
            write!(out, "{}", moment.format(format))
                .map_err(|_| format!("el patrón `{format}` no es válido"))?;
            Ok(Done::of(Value::String(out)))
        }
        "date.add" => {
            let amount = need(params, "amount")?;
            let millis = util::parse_signed_millis(amount)
                .ok_or_else(|| format!("`{amount}` no es una duración (probá `-1d` o `2h`)"))?;
            let base = match text(params, "value") {
                Some(value) => chrono::DateTime::parse_from_rfc3339(value)
                    .map_err(|error| format!("`{value}` no es una fecha ISO 8601: {error}"))?,
                None => chrono::Local::now().fixed_offset(),
            };
            let moved = base
                .checked_add_signed(chrono::Duration::milliseconds(millis))
                .ok_or("la fecha resultante se sale de rango")?;
            Ok(Done::of(Value::String(moved.to_rfc3339())))
        }
        "notify.toast" => {
            let title = text(params, "title").unwrap_or("Boetos");
            let body = text(params, "body").unwrap_or_default();
            env.inner.host.notify(key, title, body).await?;
            Ok(Done::of(json!({"shown": true})))
        }
        "tts.speak" => {
            env.inner.host.speak(key, need(params, "text")?).await?;
            Ok(Done::of(json!({"spoken": true})))
        }
        "panel.show" => {
            let title = text(params, "title").unwrap_or("Workflow");
            let body = text(params, "body").unwrap_or_default();
            env.inner.host.show_in_panel(key, title, body).await?;
            Ok(Done::of(json!({"shown": true})))
        }
        "log" => {
            let message = need(params, "message")?;
            let level = text(params, "level").unwrap_or("info");
            Ok(Done::of(json!({"message": message, "level": level}))
                .note(format!("[{level}] {message}")))
        }
        kind if kind.starts_with("file.") => file_node(env, kind, params).await,
        "mcp.call" | "mcp.query" => mcp_node(env, kind, params, key).await,
        "mcp.read_resource" => {
            let server = fixed(params, "server")?;
            let uri = fixed(params, "uri")?;
            let entry = format!("{server}:{uri}");
            if !env.def.permissions.mcp_resources.contains(&entry) {
                return Err(format!("«{entry}» no está en `permissions.mcp_resources`"));
            }
            let reply = env.inner.host.mcp_read_resource(key, server, uri).await?;
            mcp_output(&reply)
        }
        "clipboard.read" => {
            if !env.def.permissions.clipboard.read {
                return Err("falta `permissions.clipboard.read`".into());
            }
            let text = env.inner.host.clipboard_read(key).await?;
            let kept: String = text.chars().take(MAX_CLIPBOARD_CHARS).collect();
            let truncated = kept.len() < text.len();
            let mut done = Done::of(json!({"text": kept, "truncated": truncated}));
            done.untrusted = true;
            Ok(done)
        }
        "clipboard.write" => {
            if !env.def.permissions.clipboard.write {
                return Err("falta `permissions.clipboard.write`".into());
            }
            env.inner
                .host
                .clipboard_write(key, need(params, "text")?)
                .await?;
            Ok(Done::of(json!({"copied": true})))
        }
        "url.open" => {
            let url = need(params, "url")?;
            if url
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '"')
            {
                return Err("la URL no puede llevar espacios ni comillas".into());
            }
            check_domain(url, &env.def.permissions.net)?;
            env.inner.host.open_url(key, url).await?;
            Ok(Done::of(json!({"opened": true})))
        }
        "app.open" => {
            let app = need(params, "app")?;
            if !env.def.permissions.apps.iter().any(|entry| entry == app) {
                return Err(format!("«{app}» no está en `permissions.apps`"));
            }
            env.inner.host.open_app(key, app).await?;
            Ok(Done::of(json!({"opened": true})))
        }
        "http.request" => http_node(env, params, key).await,
        "rss.read" => rss_node(env, params, key).await,
        other => Err(format!("el motor no sabe ejecutar `{other}`")),
    }
}

/// Identidad de un elemento: el valor que señala `by`, o el elemento entero.
fn identity<'a>(item: &'a Value, by: Option<&str>) -> Option<&'a Value> {
    match by {
        Some(pointer) => item.pointer(pointer),
        None => Some(item),
    }
}

/// `data.dedupe`. Del pasado se guardan solo huellas, con las más nuevas al final.
async fn dedupe_node(env: &Env<'_>, params: &Value, ctx: &mut Ctx) -> Result<Done, String> {
    let items = params
        .get("items")
        .and_then(Value::as_array)
        .ok_or("`items` tiene que ser una lista")?;
    let key = format!("dedupe:{}", need(params, "key")?);
    let by = text(params, "by");
    let keep = params
        .get("keep")
        .and_then(Value::as_u64)
        .unwrap_or(1000)
        .clamp(1, 3000) as usize;
    let _gate = env.inner.state_gate.lock().await;
    let state = env
        .inner
        .runs
        .state_all(&env.def.id)
        .await
        .map_err(|error| format!("no se pudo leer el estado: {error}"))?;
    let mut seen: Vec<String> = state
        .get(&key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut known: HashSet<String> = seen.iter().cloned().collect();
    let mut fresh = Vec::new();
    for item in items {
        let id = identity(item, by)
            .ok_or_else(|| format!("un elemento no tiene `{}`", by.unwrap_or_default()))?;
        let digest = Sha256::digest(id.to_string().as_bytes());
        let print = digest.iter().take(8).fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        });
        if known.insert(print.clone()) {
            seen.push(print);
            fresh.push(item.clone());
        }
    }
    let count = fresh.len();
    let output = json!({"new": fresh, "count": count});
    if env.shared.dry {
        return Ok(Done::of(output).note("en seco: no se recordó nada"));
    }
    if count > 0 {
        let excess = seen.len().saturating_sub(keep);
        let value = json!(&seen[excess..]);
        env.inner
            .runs
            .state_set(&env.def.id, &key, &value, super::now_secs())
            .await
            .map_err(|error| format!("no se pudo guardar el estado: {error}"))?;
        ctx.state.insert(key, value);
    }
    Ok(Done::of(output))
}

/// `data.diff`: en listas compara elementos; en objetos, claves.
fn diff(params: &Value) -> Value {
    let before = params.get("before").unwrap_or(&Value::Null);
    let after = params.get("after").unwrap_or(&Value::Null);
    let by = text(params, "by");
    let (mut added, mut removed, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    match (before, after) {
        (Value::Array(old), Value::Array(new)) => {
            let index = |list: &[Value]| -> HashMap<String, Value> {
                list.iter()
                    .map(|item| {
                        let id = identity(item, by).unwrap_or(item);
                        (id.to_string(), item.clone())
                    })
                    .collect()
            };
            let (old_by_id, new_by_id) = (index(old), index(new));
            for item in new {
                match old_by_id.get(&identity(item, by).unwrap_or(item).to_string()) {
                    None => added.push(item.clone()),
                    Some(previous) if previous != item => {
                        changed.push(json!({"before": previous, "after": item}));
                    }
                    Some(_) => {}
                }
            }
            removed.extend(
                old.iter()
                    .filter(|item| {
                        !new_by_id.contains_key(&identity(item, by).unwrap_or(item).to_string())
                    })
                    .cloned(),
            );
        }
        (Value::Object(old), Value::Object(new)) => {
            for (name, value) in new {
                match old.get(name) {
                    None => added.push(json!(name)),
                    Some(previous) if previous != value => changed.push(json!(name)),
                    Some(_) => {}
                }
            }
            removed.extend(
                old.keys()
                    .filter(|name| !new.contains_key(*name))
                    .map(|name| json!(name)),
            );
        }
        _ => {}
    }
    json!({"equal": before == after, "added": added, "removed": removed, "changed": changed})
}

fn regex_node(params: &Value) -> Result<Done, String> {
    let input = need(params, "input")?;
    let pattern = need(params, "pattern")?;
    let regex = regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .build()
        .map_err(|error| format!("la expresión regular no es válida: {error}"))?;
    let output = match text(params, "mode").unwrap_or("match") {
        "match" => Value::Bool(regex.is_match(input)),
        "extract" => Value::Array(
            regex
                .captures_iter(input)
                .map(|found| {
                    if found.len() > 1 {
                        Value::Array(
                            found
                                .iter()
                                .skip(1)
                                .map(|group| {
                                    group.map_or(Value::Null, |m| Value::String(m.as_str().into()))
                                })
                                .collect(),
                        )
                    } else {
                        Value::String(found[0].to_owned())
                    }
                })
                .collect(),
        ),
        "replace" => {
            let replacement = text(params, "replacement").unwrap_or_default();
            Value::String(regex.replace_all(input, replacement).into_owned())
        }
        other => return Err(format!("modo `{other}` desconocido")),
    };
    Ok(Done::of(output))
}

/// Runs `llm.call` with its acquired slot. The owner of the reservation survives
/// a dropped node future so a cancellation cannot lose track of a committed charge.
/// Returns the model result or a node error suitable for the run trace.
pub(super) async fn llm_node(
    env: &Env<'_>,
    params: &Value,
    key: &str,
    permit: OwnedSemaphorePermit,
) -> Result<Done, String> {
    let schema = params.get("output_schema").cloned();
    let mut request = LlmRequest {
        prompt: need(params, "prompt")?.to_owned(),
        system: text(params, "system").map(str::to_owned),
        model: text(params, "model").map(str::to_owned),
        max_tokens: None,
        output_schema: schema.clone(),
    };
    let runs = Arc::clone(&env.inner.runs);
    let host = Arc::clone(&env.inner.host);
    let input = host.llm_input_bound(&request);
    let key = key.to_owned();
    let reservation = TokenRequest {
        key: uuid::Uuid::new_v4().to_string(),
        run_id: env.shared.run_id.clone(),
        at: super::now_secs(),
        input,
        max_output: params
            .get("max_tokens")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(u32::MAX),
        run_limit: env
            .def
            .permissions
            .llm
            .max_tokens_per_run
            .min(env.shared.token_budget),
        daily_limit: env.inner.limits.max_tokens_per_day,
    };
    let (mut send, receive) = oneshot::channel();
    tokio::spawn(async move {
        let _permit = permit;
        if send.is_closed() {
            return;
        }
        let reservation_key = reservation.key.clone();
        let result = async {
            let cap = runs.reserve_tokens(reservation).await
                .map_err(|_| "no se pudo reservar el presupuesto de tokens")??;
            request.max_tokens = Some(cap);
            let mut dispatched = false;
            let reply = tokio::select! {
                biased;
                () = send.closed() => {
                    let message = "se canceló la llamada al modelo".into();
                    Err(if dispatched { LlmFailure::UnknownUsage(message) } else { LlmFailure::NotSent(message) })
                }
                reply = async {
                    dispatched = true;
                    host.llm(&key, request).await
                } => reply,
            };
            let reply = match reply {
                Ok(reply) => reply,
                Err(LlmFailure::UnknownUsage(message)) => return Err(message),
                Err(LlmFailure::NotSent(message)) => {
                    runs.settle_tokens(&reservation_key, 0).await
                        .map_err(|_| "no se pudo devolver la reserva de tokens")?;
                    return Err(message);
                }
            };
            let charged = input + u64::from(cap);
            let tokens = if let Some((actual_input, actual_output)) = reply.usage {
                let actual = actual_input.saturating_add(actual_output);
                if actual > charged || actual_output > u64::from(cap) {
                    return Err("la respuesta del modelo superó el presupuesto reservado".into());
                }
                runs.settle_tokens(&reservation_key, actual).await
                    .map_err(|_| "no se pudo guardar el consumo de tokens")?;
                actual
            } else {
                charged
            };
            Ok((reply, tokens))
        }.await;
        let _ = send.send(result);
    });
    let (reply, tokens) = receive
        .await
        .map_err(|_| "se interrumpió la llamada al modelo")??;
    let output = match schema {
        Some(schema) => {
            let value = parse_model_json(&reply.text)?;
            let validator = jsonschema::validator_for(&schema)
                .map_err(|error| format!("`output_schema` no es válido: {error}"))?;
            let errors: Vec<String> = validator
                .iter_errors(&value)
                .map(|error| error.to_string())
                .collect();
            if !errors.is_empty() {
                return Err(format!(
                    "la respuesta del modelo no cumple el esquema: {}",
                    errors.join("; ")
                ));
            }
            value
        }
        None => json!({"text": reply.text}),
    };
    Ok(Done {
        output,
        tokens,
        untrusted: true,
        note: None,
    })
}

/// Recorta un texto para un mensaje de error.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

/// Nodos `file.*`: corren fuera del hilo del motor y solo dentro de `permissions.fs`.
async fn file_node(env: &Env<'_>, kind: &str, params: &Value) -> Result<Done, String> {
    let fs = &env.def.permissions.fs;
    let (read, write) = (fs.read.clone(), fs.write.clone());
    let (kind_owned, params_owned) = (kind.to_owned(), params.clone());
    let output = tokio::task::spawn_blocking(move || {
        files::run(
            &files::Roots::new(&read, &write),
            &kind_owned,
            &params_owned,
        )
    })
    .await
    .map_err(|_| "la operación de archivo se interrumpió")??;
    let mut done = Done::of(output);
    done.untrusted = kind == "file.read";
    Ok(done)
}

/// Un par `servidor:herramienta` tiene que estar declarado.
fn require_mcp_permission(env: &Env<'_>, server: &str, tool: &str) -> Result<(), String> {
    let pair = format!("{server}:{tool}");
    if env.def.permissions.mcp.contains(&pair) {
        Ok(())
    } else {
        Err(format!(
            "«{pair}» no está declarado en `permissions.mcp` del workflow"
        ))
    }
}

/// Servidor y herramienta son texto fijo de la definición, nunca una expresión.
fn fixed<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    let value = need(params, key)?;
    if value.contains("{{") || value.contains("{%") {
        return Err(format!(
            "`{key}` es fijo en la definición: no puede venir de una expresión"
        ));
    }
    Ok(value)
}

fn mcp_output(reply: &super::host::McpReply) -> Result<Done, String> {
    if reply.is_error {
        return Err(format!(
            "la herramienta informó un error: {}",
            clip(&reply.text, 300)
        ));
    }
    let parsed = serde_json::from_str::<Value>(&reply.text).unwrap_or(Value::Null);
    Ok(Done {
        output: json!({"text": reply.text, "json": parsed}),
        tokens: 0,
        untrusted: true,
        note: None,
    })
}

/// `mcp.call` y `mcp.query` (la segunda solo acepta herramientas de solo lectura).
async fn mcp_node(env: &Env<'_>, kind: &str, params: &Value, key: &str) -> Result<Done, String> {
    let server = fixed(params, "server")?;
    let tool = fixed(params, "tool")?;
    require_mcp_permission(env, server, tool)?;
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(value) if value.is_object() => value.clone(),
        Some(_) => return Err("`arguments` debe ser un objeto".into()),
    };
    let reply = env
        .inner
        .host
        .mcp_call(key, server, tool, arguments, kind == "mcp.query")
        .await?;
    mcp_output(&reply)
}

const HTTP_MAX_BYTES: usize = 1024 * 1024;

/// Arma el pedido, exige el dominio y lo manda al host.
async fn fetch(
    env: &Env<'_>,
    key: &str,
    method: &str,
    params: &Value,
) -> Result<super::host::HttpReply, String> {
    let url = need(params, "url")?;
    let net = &env.def.permissions.net;
    check_domain(url, net)?;
    let headers = params
        .get("headers")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(name, value)| (name.clone(), as_text(value)))
                .collect()
        })
        .unwrap_or_default();
    let body = match params.get("body") {
        None | Some(Value::Null) => None,
        Some(value) => Some(as_text(value)),
    };
    let timeout = params
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 60);
    let max_bytes =
        params
            .get("max_bytes")
            .and_then(Value::as_u64)
            .map_or(HTTP_MAX_BYTES, |asked| {
                usize::try_from(asked)
                    .unwrap_or(HTTP_MAX_BYTES)
                    .min(HTTP_MAX_BYTES)
            });
    env.inner
        .host
        .http(
            key,
            HttpRequest {
                method: method.to_owned(),
                url: url.to_owned(),
                headers,
                body,
                timeout_ms: timeout * 1000,
                max_bytes,
                allowed_domains: net.clone(),
            },
        )
        .await
}

async fn http_node(env: &Env<'_>, params: &Value, key: &str) -> Result<Done, String> {
    let method = text(params, "method").unwrap_or("GET").to_ascii_uppercase();
    if !["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
        return Err(format!("el método `{method}` no está permitido"));
    }
    let reply = fetch(env, key, &method, params).await?;
    let parsed = serde_json::from_str::<Value>(&reply.body).unwrap_or(Value::Null);
    Ok(Done {
        output: json!({
            "status": reply.status,
            "ok": (200..300).contains(&reply.status),
            "body": reply.body,
            "json": parsed,
            "truncated": reply.truncated,
        }),
        tokens: 0,
        untrusted: true,
        note: None,
    })
}

async fn rss_node(env: &Env<'_>, params: &Value, key: &str) -> Result<Done, String> {
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(20, |asked| asked.clamp(1, 100));
    let reply = fetch(env, key, "GET", params).await?;
    if !(200..300).contains(&reply.status) {
        return Err(format!("el sitio respondió {}", reply.status));
    }
    let items = util::parse_feed(&reply.body, usize::try_from(limit).unwrap_or(20));
    Ok(Done {
        output: json!({"items": items, "count": items.len()}),
        tokens: 0,
        untrusted: true,
        note: None,
    })
}

/// El JSON de una respuesta, aunque venga dentro de un bloque ```json.
fn parse_model_json(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(trimmed, str::trim);
    serde_json::from_str(unfenced)
        .map_err(|error| format!("la respuesta del modelo no es JSON: {error}"))
}

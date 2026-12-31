//! El nodo `llm.call`: cupo simultáneo, reserva de tokens y cobro (ADR-0026).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    sync::{Notify, Semaphore, oneshot},
    time::{error::Elapsed, timeout},
};

use super::{
    host::{LlmFailure, LlmReply, LlmRequest, NodeHost},
    nodes::{Done, Env, need, parse_model_json, text},
    store::{RunStore, TokenRequest},
};

/// Lo que comparten todas las llamadas al modelo del motor.
pub(crate) struct LlmState {
    /// Llamadas simultáneas entre todos los workflows.
    slots: Arc<Semaphore>,
    /// Una admisión a la vez: mirar quién tiene saldo apartado y reservar no puede cruzarse.
    admission: tokio::sync::Mutex<()>,
    /// Llamadas con saldo apartado, por workflow raíz.
    in_flight: Mutex<HashMap<String, usize>>,
    /// Avisa que una llamada soltó su reserva.
    released: Notify,
}

impl LlmState {
    /// `parallel` llamadas a la vez como mucho (una como mínimo).
    pub(crate) fn new(parallel: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(parallel.clamp(1, Semaphore::MAX_PERMITS))),
            admission: tokio::sync::Mutex::new(()),
            in_flight: Mutex::new(HashMap::new()),
            released: Notify::new(),
        }
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, HashMap<String, usize>> {
        self.in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Anota una reserva viva y la borra al soltarse, también si la llamada falla.
struct InFlight {
    state: Arc<LlmState>,
    workflow_id: String,
}

impl InFlight {
    fn new(state: Arc<LlmState>, workflow_id: String) -> Self {
        *state.counts().entry(workflow_id.clone()).or_default() += 1;
        Self { state, workflow_id }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut counts = self.state.counts();
        if let Some(count) = counts.get_mut(&self.workflow_id) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.workflow_id);
            }
        }
        drop(counts);
        self.state.released.notify_waiters();
    }
}

/// Todo lo que la tarea de la llamada necesita sin depender del nodo que la pidió.
struct Call {
    state: Arc<LlmState>,
    runs: Arc<dyn RunStore>,
    host: Arc<dyn NodeHost>,
    workflow_id: String,
    key: String,
    request: LlmRequest,
    reservation: TokenRequest,
}

/// Ejecuta `llm.call`. El plazo `limit` del nodo empieza cuando la llamada ya tiene cupo y
/// saldo: la espera solo cuenta para el plazo del run.
///
/// La reserva vive en una tarea aparte, así que abandonar este futuro (cancelación o plazo) no
/// pierde de vista un cobro ya guardado.
///
/// # Errores
/// `Elapsed` si el modelo no contestó en `limit`; el error interno es el texto para la traza.
pub(super) async fn call(
    env: &Env<'_>,
    params: &Value,
    key: &str,
    limit: Duration,
) -> Result<Result<Done, String>, Elapsed> {
    let schema = params.get("output_schema").cloned();
    let prompt = match need(params, "prompt") {
        Ok(prompt) => prompt.to_owned(),
        Err(error) => return Ok(Err(error)),
    };
    let request = LlmRequest {
        prompt,
        system: text(params, "system").map(str::to_owned),
        model: text(params, "model").map(str::to_owned),
        max_tokens: None,
        output_schema: schema.clone(),
    };
    let host = Arc::clone(&env.inner.host);
    let reservation = TokenRequest {
        key: uuid::Uuid::new_v4().to_string(),
        run_id: env.shared.run_id.clone(),
        at: super::now_secs(),
        input: host.llm_input_bound(&request),
        max_output: params
            .get("max_tokens")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(u32::MAX),
        min_output: 1,
        run_limit: env
            .def
            .permissions
            .llm
            .max_tokens_per_run
            .min(env.shared.token_budget),
        daily_limit: env.inner.limits.max_tokens_per_day,
    };
    let call = Call {
        state: Arc::clone(&env.inner.llm),
        runs: Arc::clone(&env.inner.runs),
        host,
        workflow_id: env.shared.workflow_id.clone(),
        key: key.to_owned(),
        request,
        reservation,
    };
    let (admitted, admission) = oneshot::channel();
    let (mut send, receive) = oneshot::channel();
    tokio::spawn(async move {
        if let Some(result) = dispatch(call, admitted, &mut send).await {
            let _ = send.send(result);
        }
    });
    // Sin admisión el canal se cierra enseguida y el motivo llega por `receive`.
    let _ = admission.await;
    let reply = timeout(limit, receive).await?;
    Ok(reply
        .unwrap_or_else(|_| Err("se interrumpió la llamada al modelo".into()))
        .and_then(|(reply, tokens)| done(schema, &reply.text, tokens)))
}

/// Espera cupo y saldo, llama al modelo y cobra. `None` si el nodo ya no espera la respuesta
/// y no se llegó a reservar nada.
async fn dispatch(
    mut call: Call,
    admitted: oneshot::Sender<()>,
    send: &mut oneshot::Sender<Result<(LlmReply, u64), String>>,
) -> Option<Result<(LlmReply, u64), String>> {
    // Sin tope de salida el consumo no se puede acotar: corre sola dentro de su presupuesto.
    let capped = call.host.llm_caps_output().await;
    if !capped {
        call.reservation.max_output = u32::MAX;
    }
    let (_permit, _in_flight, cap) = loop {
        let permit = tokio::select! {
            () = send.closed() => return None,
            permit = Arc::clone(&call.state.slots).acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => return Some(Err("no se pudo obtener un cupo del modelo".into())),
            },
        };
        let admission = call.state.admission.lock().await;
        if send.is_closed() {
            return None;
        }
        let released = call.state.released.notified();
        tokio::pin!(released);
        released.as_mut().enable();
        // Con saldo apartado por otra llamada se pide la salida completa: si no entra, se espera
        // lo que esa devuelva en vez de fallar o recortar la respuesta.
        let busy = call.state.counts().contains_key(&call.workflow_id);
        let mut ask = call.reservation.clone();
        if busy {
            ask.min_output = ask.max_output;
        }
        match call.runs.reserve_tokens(ask).await {
            Err(_) => return Some(Err("no se pudo reservar el presupuesto de tokens".into())),
            Ok(Ok(cap)) => {
                let in_flight = InFlight::new(Arc::clone(&call.state), call.workflow_id.clone());
                break (permit, in_flight, cap);
            }
            Ok(Err(denial)) if !busy => return Some(Err(denial)),
            Ok(Err(_)) => {
                drop(admission);
                drop(permit);
                tokio::select! {
                    () = send.closed() => return None,
                    () = released => {}
                }
            }
        }
    };
    let _ = admitted.send(());
    Some(charge(call, cap, capped, send).await)
}

/// Llama al modelo con una reserva de `cap` tokens de salida ya guardada y la ajusta.
async fn charge(
    call: Call,
    cap: u32,
    capped: bool,
    send: &mut oneshot::Sender<Result<(LlmReply, u64), String>>,
) -> Result<(LlmReply, u64), String> {
    let Call {
        runs,
        host,
        key,
        mut request,
        reservation,
        ..
    } = call;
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
            runs.settle_tokens(&reservation.key, 0)
                .await
                .map_err(|_| "no se pudo devolver la reserva de tokens")?;
            return Err(message);
        }
    };
    let reserved = reservation.input.saturating_add(u64::from(cap));
    let (actual, output) = match reply.usage {
        Some((input, output)) => (input.saturating_add(output), output),
        // Sin datos de consumo se estima por bytes: un token ocupa al menos uno.
        None => {
            let bytes = reply.text.len() as u64;
            let output = if capped {
                bytes.min(u64::from(cap))
            } else {
                bytes
            };
            (reservation.input.saturating_add(output), output)
        }
    };
    let over = actual > reserved || output > u64::from(cap);
    // Con tope, pasarse es un proveedor que no lo respetó: queda cobrada la reserva entera.
    if !(over && capped) {
        runs.settle_tokens(&reservation.key, actual)
            .await
            .map_err(|_| "no se pudo guardar el consumo de tokens")?;
    }
    if over {
        return Err("la respuesta del modelo superó el presupuesto reservado".into());
    }
    Ok((reply, actual))
}

/// La salida del nodo: el texto, o el JSON que cumple `schema`.
fn done(schema: Option<Value>, text: &str, tokens: u64) -> Result<Done, String> {
    let output = match schema {
        Some(schema) => {
            let value = parse_model_json(text)?;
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
        None => json!({"text": text}),
    };
    Ok(Done {
        output,
        tokens,
        untrusted: true,
        note: None,
    })
}

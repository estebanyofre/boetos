//! Pausas para la persona (`human.*`, TK #66): reloj del run que se detiene
//! mientras se espera y lectura de la respuesta.

use std::{sync::Mutex, time::Duration};

use serde_json::{Value, json};
use tokio::{
    sync::oneshot,
    time::{Instant, sleep, sleep_until},
};

/// Plazo de una pausa sin `timeout` en el nodo.
pub(crate) const DEFAULT_WAIT: Duration = Duration::from_secs(24 * 3600);
/// Tope del plazo de una pausa.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(7 * 24 * 3600);
/// Puerto que toma una pausa vencida.
pub(crate) const EXPIRED: &str = "expired";

/// Plazo del run que no avanza mientras alguna rama espera a la persona.
pub(crate) struct RunClock {
    base: Instant,
    pause: Mutex<Pause>,
}

#[derive(Default)]
struct Pause {
    holders: u32,
    since: Option<Instant>,
    total: Duration,
}

impl RunClock {
    pub fn new(base: Instant) -> Self {
        Self {
            base,
            pause: Mutex::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pause> {
        self.pause
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Vencimiento vigente; `None` mientras está en pausa.
    fn deadline(&self) -> Option<Instant> {
        let pause = self.lock();
        (pause.holders == 0).then(|| self.base + pause.total)
    }

    pub fn expired(&self) -> bool {
        self.deadline().is_some_and(|at| Instant::now() >= at)
    }

    /// Termina cuando el plazo vence, descontadas las pausas.
    pub async fn wait(&self) {
        loop {
            match self.deadline() {
                Some(at) if Instant::now() >= at => return,
                Some(at) => sleep_until(at).await,
                None => sleep(Duration::from_secs(1)).await,
            }
        }
    }

    /// Detiene el reloj. `true` si era la primera rama en pausa.
    pub fn pause(&self) -> bool {
        let mut pause = self.lock();
        pause.holders += 1;
        if pause.holders > 1 {
            return false;
        }
        pause.since = Some(Instant::now());
        true
    }

    /// Libera una pausa. `true` si era la última y el reloj vuelve a correr.
    pub fn resume(&self) -> bool {
        let mut pause = self.lock();
        pause.holders = pause.holders.saturating_sub(1);
        if pause.holders > 0 {
            return false;
        }
        if let Some(since) = pause.since.take() {
            pause.total += since.elapsed();
        }
        true
    }
}

/// Lo que respondió la persona, ya validado.
pub(crate) struct Answered {
    pub output: Value,
    pub port: &'static str,
}

/// Una pausa abierta, esperando su respuesta.
pub(crate) struct Pending {
    pub node_type: String,
    /// Parámetros evaluados completos (la traza puede recortarlos).
    pub params: Value,
    pub sender: oneshot::Sender<Answered>,
}

/// Interpreta la respuesta a una pausa de tipo `node_type`. `accept` en falso
/// es un rechazo y `value` se ignora. Con `accept`, `value` es: nada para
/// `human.approve`, el objeto del formulario para `human.form`, la opción para
/// `human.choose` y el texto corregido (o `null` para dejarlo como está) para
/// `human.review_edit`.
///
/// # Errores
/// Texto para la persona si `value` no sirve para esa pausa.
pub(crate) fn resolve(
    node_type: &str,
    params: &Value,
    accept: bool,
    value: Value,
) -> Result<Answered, String> {
    let kind = node_type.split('@').next().unwrap_or(node_type);
    if !accept {
        return Ok(Answered {
            output: json!({"approved": false}),
            port: "rejected",
        });
    }
    let (output, port) = match kind {
        "human.approve" => (json!({"approved": true}), "approved"),
        "human.form" => {
            let schema = params.get("schema").ok_or("la pausa no tiene formulario")?;
            let validator = jsonschema::validator_for(schema)
                .map_err(|error| format!("el formulario no es un esquema válido: {error}"))?;
            let errors: Vec<String> = validator
                .iter_errors(&value)
                .map(|error| format!("{}: {error}", error.instance_path()))
                .collect();
            if !errors.is_empty() {
                return Err(errors.join("; "));
            }
            (json!({"values": value}), "answered")
        }
        "human.choose" => {
            let options = params.get("options").and_then(Value::as_array);
            if !options.is_some_and(|options| options.contains(&value)) {
                return Err("elegí una de las opciones ofrecidas".into());
            }
            (json!({"choice": value}), "answered")
        }
        "human.review_edit" => {
            let text = match value {
                Value::Null => params.get("text").cloned().unwrap_or(Value::Null),
                Value::String(text) => Value::String(text),
                _ => return Err("la corrección tiene que ser un texto".into()),
            };
            (json!({"text": text}), "approved")
        }
        other => return Err(format!("`{other}` no es una pausa conocida")),
    };
    Ok(Answered { output, port })
}

/// Salida de una pausa en una ejecución en seco, con la forma de la real.
pub(crate) fn simulated(node_type: &str, params: &Value) -> Value {
    match node_type.split('@').next().unwrap_or(node_type) {
        "human.form" => json!({"values": {}}),
        "human.choose" => json!({"choice": params["options"].get(0)}),
        "human.review_edit" => json!({"text": params.get("text")}),
        _ => json!({"approved": true}),
    }
}

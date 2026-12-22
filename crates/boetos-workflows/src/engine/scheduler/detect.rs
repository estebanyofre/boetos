//! Decisión de sondeo independiente del reloj, la base y el motor.
//!
//! Cada medición propone el estado que se puede guardar ahora y, si hay un
//! disparo, el que solo se debe confirmar cuando termine bien.

use std::{cmp::Ordering, collections::VecDeque, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Expressions, engine::util};

/// Cursor persistente. `None` significa que todavía no hay valor confirmado;
/// `Some(null)` es una medición válida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PollState {
    #[serde(
        default,
        deserialize_with = "observed",
        skip_serializing_if = "Option::is_none"
    )]
    pub previous: Option<Value>,
    #[serde(default)]
    pub seen: VecDeque<String>,
    pub pending: Option<Pending>,
}

/// Al deserializar, conserva el `null` explícito como valor medido.
fn observed<'de, D>(decoder: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(decoder).map(Some)
}

/// Candidato que tiene que sostenerse hasta cumplir `for`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub value: Value,
    /// Instante de la primera medición coincidente, en segundos Unix.
    pub since: u64,
}

/// Estado persistible aun si no se dispara, más el candidato que requiere
/// confirmación al terminar un run con éxito.
pub struct Observation {
    pub state: PollState,
    pub fire: Option<Fire>,
}

/// Datos que verá el grafo al disparar, y su cursor posterior al éxito.
pub struct Fire {
    pub previous: Option<Value>,
    pub value: Value,
    pub committed: PollState,
}

/// Configuración tipada de `detect`; se lee de los parámetros ya validados.
#[derive(Clone, Debug, Deserialize)]
pub struct Detection {
    pub key: String,
    strategy: Strategy,
    #[serde(default = "prime_default")]
    prime_on_enable: bool,
    #[serde(rename = "for")]
    hold: Option<String>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default = "history_default")]
    history: usize,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Strategy {
    Changed,
    Unique,
    Greatest,
}

fn prime_default() -> bool {
    true
}

fn history_default() -> usize {
    1000
}

impl Detection {
    /// Observa `value` a `now` (segundos Unix), con las variables de la sonda
    /// en `scope`. Una condición inválida o un cursor incompatible devuelve
    /// error sin proponer ningún cambio persistente.
    pub fn observe(
        &self,
        mut state: PollState,
        value: Value,
        now: u64,
        expr: &Expressions,
        scope: &Value,
    ) -> Result<Observation, String> {
        if value.to_string().len() > util::MAX_STATE_BYTES {
            return Err("la clave del sondeo supera 64 KiB".into());
        }
        let candidate = self.candidate(&state, &value)?;
        let Some(candidate) = candidate else {
            // Una primera lista vacía también ceba: lo que aparezca después es nuevo.
            if state.previous.is_none() {
                self.commit(&mut state, value);
            }
            state.pending = None;
            return Ok(Observation { state, fire: None });
        };
        if state.previous.is_none() && self.prime_on_enable {
            self.commit(&mut state, value);
            return Ok(Observation { state, fire: None });
        }

        let mut scope = scope.clone();
        scope["trigger"] = json!({
            "kind": "poll", "previous": state.previous, "value": candidate
        });
        for condition in [&self.from, &self.to].into_iter().flatten() {
            let verdict = expr
                .eval(condition, &scope)
                .map_err(|error| error.to_string())?;
            if !util::truthy(&verdict) {
                state.pending = None;
                return Ok(Observation { state, fire: None });
            }
        }
        if let Some(hold) = &self.hold {
            let duration = util::parse_duration(hold).ok_or("duración inválida en `detect.for`")?;
            let pending = state.pending.get_or_insert_with(|| Pending {
                value: candidate.clone(),
                since: now,
            });
            if !util::same(&pending.value, &candidate) {
                *pending = Pending {
                    value: candidate.clone(),
                    since: now,
                };
            }
            if Duration::from_secs(now.saturating_sub(pending.since)) < duration {
                return Ok(Observation { state, fire: None });
            }
        }
        let mut committed = state.clone();
        self.commit(&mut committed, value);
        let fire = Fire {
            previous: state.previous.clone(),
            value: candidate,
            committed,
        };
        Ok(Observation {
            state,
            fire: Some(fire),
        })
    }

    /// Selecciona el valor que se compara o los ids nuevos de una lista.
    fn candidate(&self, state: &PollState, value: &Value) -> Result<Option<Value>, String> {
        match self.strategy {
            Strategy::Changed => Ok(state
                .previous
                .as_ref()
                .is_none_or(|previous| !util::same(previous, value))
                .then(|| value.clone())),
            Strategy::Unique => {
                let mut fresh = Vec::new();
                for id in ids(value) {
                    if !state.seen.contains(&fingerprint(id))
                        && !fresh.iter().any(|seen| util::same(seen, id))
                    {
                        fresh.push(id.clone());
                    }
                }
                if fresh.is_empty() {
                    return Ok(None);
                }
                if value.is_array() {
                    Ok(Some(Value::Array(fresh)))
                } else {
                    Ok(fresh.into_iter().next())
                }
            }
            Strategy::Greatest => {
                let previous = state.previous.as_ref().unwrap_or(value);
                let ordering = compare_cursor(value, previous)
                    .ok_or("`greatest` requiere dos números o dos fechas del mismo formato")?;
                Ok((state.previous.is_none() || ordering == Ordering::Greater)
                    .then(|| value.clone()))
            }
        }
    }

    /// Confirma una medición y mantiene acotado el historial de `unique`.
    fn commit(&self, state: &mut PollState, value: Value) {
        if matches!(self.strategy, Strategy::Unique) {
            let limit = self.history.clamp(1, 10_000);
            for id in ids(&value) {
                let key = fingerprint(id);
                if !state.seen.contains(&key) {
                    state.seen.push_back(key);
                    if state.seen.len() > limit {
                        state.seen.pop_front();
                    }
                }
            }
        }
        state.previous = Some(value);
        state.pending = None;
    }
}

/// Trata una clave escalar como un único id, o los elementos como ids separados.
fn ids(value: &Value) -> &[Value] {
    value
        .as_array()
        .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
}

/// Guarda solo una huella por id, de tamaño fijo aunque la clave sea compuesta.
fn fingerprint(value: &Value) -> String {
    Sha256::digest(value.to_string())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Ordena números o fechas sin redondear enteros representables como `i128`.
fn compare_cursor(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            let integer = |n: &serde_json::Number| {
                n.as_i64()
                    .map(i128::from)
                    .or_else(|| n.as_u64().map(i128::from))
            };
            match (integer(a), integer(b)) {
                (Some(a), Some(b)) => Some(a.cmp(&b)),
                _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
            }
        }
        (Value::String(a), Value::String(b)) => {
            if let (Ok(a), Ok(b)) = (
                chrono::DateTime::parse_from_rfc3339(a),
                chrono::DateTime::parse_from_rfc3339(b),
            ) {
                return Some(a.cmp(&b));
            }
            let date = |text| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
            Some(date(a)?.cmp(&date(b)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deserializa una regla como lo hace el planificador desde el catálogo.
    fn detection(value: Value) -> Detection {
        let mut parameters = json!({"key": "nodes.probe.output", "strategy": "changed"});
        parameters
            .as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        serde_json::from_value(parameters).unwrap()
    }

    /// Mide un valor en un contexto vacío; las condiciones aún ven `trigger`.
    fn observe(rule: &Detection, state: PollState, value: Value, now: u64) -> Observation {
        rule.observe(state, value, now, &Expressions::new(), &json!({}))
            .unwrap()
    }

    #[test]
    fn the_first_null_is_primed_and_survives_round_trip() {
        let rule = detection(json!({}));
        let primed = observe(&rule, PollState::default(), Value::Null, 0);
        assert!(primed.fire.is_none());
        let state = serde_json::from_value(serde_json::to_value(primed.state).unwrap()).unwrap();
        assert!(observe(&rule, state, Value::Null, 60).fire.is_none());
    }

    #[test]
    fn the_change_is_retried_until_its_run_commits() {
        let rule = detection(json!({}));
        let primed = observe(&rule, PollState::default(), json!(7), 0);
        let first = observe(&rule, primed.state, json!(8), 60);
        let second = observe(&rule, first.state, json!(8), 120);
        let fire = second.fire.unwrap();
        assert_eq!(fire.previous, Some(json!(7)));
        assert_eq!(fire.value, json!(8));
        assert!(observe(&rule, fire.committed, json!(8), 180).fire.is_none());
    }

    #[test]
    fn hold_survives_restart_and_resets_when_the_value_returns() {
        let rule = detection(
            json!({"for": "2m", "from": "trigger.previous == 1", "to": "trigger.value >= 2"}),
        );
        let initial = observe(&rule, PollState::default(), json!(1), 0);
        let pending = observe(&rule, initial.state, json!(2), 60);
        let state = serde_json::from_value(serde_json::to_value(pending.state).unwrap()).unwrap();
        let reverted = observe(&rule, state, json!(1), 120);
        assert!(reverted.state.pending.is_none());
        let pending = observe(&rule, reverted.state, json!(2), 180);
        let state = serde_json::from_value(serde_json::to_value(pending.state).unwrap()).unwrap();
        assert_eq!(
            observe(&rule, state, json!(2), 300).fire.unwrap().value,
            json!(2)
        );
    }

    #[test]
    fn an_empty_first_list_primes_so_the_next_id_fires() {
        let rule = detection(json!({"strategy": "unique"}));
        let empty = observe(&rule, PollState::default(), json!([]), 0);
        assert!(empty.fire.is_none());
        let fire = observe(&rule, empty.state, json!(["a"]), 60).fire.unwrap();
        assert_eq!(fire.value, json!(["a"]));
    }

    #[test]
    fn unique_returns_only_unseen_ids_and_bounds_history() {
        let rule = detection(json!({"strategy": "unique", "history": 2}));
        let first = observe(&rule, PollState::default(), json!(["a", "b"]), 0);
        let fire = observe(&rule, first.state, json!(["b", "c", "c"]), 60)
            .fire
            .unwrap();
        assert_eq!(fire.value, json!(["c"]));
        assert_eq!(fire.committed.seen.len(), 2);
        assert_eq!(
            observe(&rule, fire.committed, json!(["a", "c"]), 120)
                .fire
                .unwrap()
                .value,
            json!(["a"])
        );
    }

    #[test]
    fn greatest_distinguishes_large_integers_and_normalizes_rfc3339_offsets() {
        assert_eq!(
            compare_cursor(
                &json!(9_007_199_254_740_993u64),
                &json!(9_007_199_254_740_992u64)
            ),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_cursor(
                &json!("2026-12-21T21:00:00+01:00"),
                &json!("2026-12-21T20:00:00Z")
            ),
            Some(Ordering::Equal)
        );
    }
}

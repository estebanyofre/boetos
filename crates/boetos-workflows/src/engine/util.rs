//! Funciones puras que usan los nodos: duraciones, recortes, mezcla de JSON y
//! veracidad de un valor.

use std::time::Duration;

use serde_json::{Map, Value};

/// Tope de lo que se guarda de una entrada o salida en el historial.
pub const MAX_STORED_BYTES: usize = 16 * 1024;
/// Tope del valor de una clave de estado persistente.
pub const MAX_STATE_BYTES: usize = 64 * 1024;

/// `500ms`, `30s`, `5m`, `2h` o `1d`.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let amount: u64 = text.get(..digits)?.parse().ok()?;
    let millis = match text.get(digits..)? {
        "ms" => amount,
        "s" => amount.checked_mul(1_000)?,
        "m" => amount.checked_mul(60_000)?,
        "h" => amount.checked_mul(3_600_000)?,
        "d" => amount.checked_mul(86_400_000)?,
        _ => return None,
    };
    Some(Duration::from_millis(millis))
}

/// Como [`parse_duration`], pero acepta un signo para restar (`-1d`). Devuelve
/// milisegundos con signo.
pub fn parse_signed_millis(text: &str) -> Option<i64> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let millis = i64::try_from(parse_duration(rest)?.as_millis()).ok()?;
    Some(if negative { -millis } else { millis })
}

/// Deja un valor listo para guardarlo en el historial: si serializado supera
/// [`MAX_STORED_BYTES`] se reemplaza por un aviso con el principio del texto.
pub fn clip(value: &Value) -> Value {
    let text = value.to_string();
    if text.len() <= MAX_STORED_BYTES {
        return value.clone();
    }
    let prefix = text.floor_char_boundary(MAX_STORED_BYTES / 4);
    let preview = &text[..prefix];
    serde_json::json!({
        "_truncated": true,
        "bytes": text.len(),
        "preview": preview
    })
}

/// Mezcla `patch` sobre `base`. Con `deep`, los objetos se combinan clave por
/// clave; sin `deep`, las claves de primer nivel de `patch` pisan a las de `base`.
pub fn merge(base: &Value, patch: &Value, deep: bool) -> Value {
    match (base, patch) {
        (Value::Object(a), Value::Object(b)) => {
            let mut out: Map<String, Value> = a.clone();
            for (key, value) in b {
                let merged = match (deep, out.get(key)) {
                    (true, Some(existing)) => merge(existing, value, true),
                    _ => value.clone(),
                };
                out.insert(key.clone(), merged);
            }
            Value::Object(out)
        }
        _ => patch.clone(),
    }
}

/// Veracidad de un valor JSON: `null`, `false`, `0`, `""`, `[]` y `{}` son falsos.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// Igualdad de JSON donde `1` y `1.0` son iguales.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// Si el texto es **una sola** plantilla `{{ expr }}`, devuelve la expresión.
/// Sirve para conservar el tipo JSON del resultado (un número sigue siendo número).
pub fn single_expression(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("{{")?.strip_suffix("}}")?;
    if inner.contains("{{") || inner.contains("}}") || inner.contains("{%") {
        return None;
    }
    Some(inner.trim())
}

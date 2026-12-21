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

/// Contenido de la primera etiqueta `<name>` de `block`, sin CDATA ni entidades.
fn tag_text(block: &str, name: &str) -> Option<String> {
    let open = block.find(&format!("<{name}"))?;
    let after = &block[open..];
    let start = after.find('>')? + 1;
    if after[..start].ends_with("/>") {
        return None;
    }
    let end = after.find(&format!("</{name}>"))?;
    let raw = after.get(start..end)?.trim();
    let raw = raw
        .strip_prefix("<![CDATA[")
        .and_then(|inner| inner.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&"),
    )
}

/// Entradas de un feed RSS (`<item>`) o Atom (`<entry>`): `title`, `link`, `id`
/// y `published`, hasta `limit`. Es una lectura tolerante, no un validador XML.
pub fn parse_feed(xml: &str, limit: usize) -> Vec<Value> {
    let (open, close) = if xml.contains("<item") {
        ("<item", "</item>")
    } else {
        ("<entry", "</entry>")
    };
    let mut items = Vec::new();
    let mut rest = xml;
    while items.len() < limit
        && let Some(start) = rest.find(open)
    {
        let Some(len) = rest[start..].find(close) else {
            break;
        };
        let block = &rest[start..start + len];
        let link = tag_text(block, "link")
            .filter(|text| !text.is_empty())
            .or_else(|| {
                let at = block.find("<link")?;
                let tag = &block[at..block[at..].find('>').map_or(block.len(), |end| at + end)];
                let href = tag.split("href=\"").nth(1)?;
                Some(href.split('"').next()?.to_owned())
            });
        let id = tag_text(block, "guid")
            .or_else(|| tag_text(block, "id"))
            .or_else(|| link.clone())
            .unwrap_or_default();
        items.push(serde_json::json!({
            "title": tag_text(block, "title").unwrap_or_default(),
            "link": link.unwrap_or_default(),
            "id": id,
            "published": tag_text(block, "pubDate")
                .or_else(|| tag_text(block, "published"))
                .or_else(|| tag_text(block, "updated"))
                .unwrap_or_default(),
        }));
        rest = &rest[start + len + close.len()..];
    }
    items
}

const HIDDEN: &str = "[oculto]";

/// ¿El nombre de un campo o parámetro dice que su valor es un secreto?
fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "authorization",
        "password",
        "passwd",
        "secret",
        "apikey",
        "token",
        "cookie",
    ]
    .iter()
    .any(|word| name.contains(word))
        || matches!(name.as_str(), "sig" | "signature" | "key")
}

/// Tapa los parámetros secretos de la consulta de una URL.
fn redact_query(text: &str) -> String {
    let Some((base, query)) = text.split_once('?') else {
        return text.to_owned();
    };
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return text.to_owned();
    }
    let query: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) if is_secret_name(name) => format!("{name}={HIDDEN}"),
            _ => pair.to_owned(),
        })
        .collect();
    format!("{base}?{}", query.join("&"))
}

/// Copia de la entrada de un paso sin secretos, para guardarla en la traza:
/// valores de texto bajo nombres como `Authorization`, `token` o `password`, y
/// los mismos parámetros en la consulta de una URL. Las **salidas** no se
/// tocan: se reutilizan al reanudar un run.
pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(name, child)| {
                    // `key` a secas es nombre de estado, no un secreto.
                    let secret = child.is_string() && name != "key" && is_secret_name(name);
                    let child = if secret {
                        Value::String(HIDDEN.into())
                    } else {
                        redact(child)
                    };
                    (name.clone(), child)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        Value::String(text) => Value::String(redact_query(text)),
        other => other.clone(),
    }
}

//! Registro de ajustes que el agente puede leer y cambiar por pedido de la persona.
//!
//! Existe porque los ajustes de la app viven en cinco lugares (preferencias SQLite,
//! archivos del host, el SO, los temas y el almacenamiento del panel) y el agente
//! necesita un único punto, con lo que admite cada uno y qué tan sensible es. Este
//! módulo es la parte pura: qué ajustes hay, de qué tipo y cuáles piden confirmación.
//! Leer y aplicar contra los servicios reales es de `desktop_host`.
//!
//! Fuera del alcance del agente, siempre: claves y credenciales, su propio nivel de aprobación, la
//! retención y el borrado del historial, y los perfiles y asignaciones MCP. No están en
//! la lista y [`refusal`] los rechaza por nombre con un motivo que el modelo puede repetir.

use serde_json::{Number, Value};

/// Cuánta confirmación exige cambiar un ajuste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensitivity {
    /// Se aplica ya; la persona ve un aviso con «Deshacer».
    Immediate,
    /// Delicado: el agente lo cambia solo si la persona se lo pidió.
    Confirm,
}

/// Forma del valor de un ajuste.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    /// Número entre `min` y `max`; `integer` lo redondea a entero.
    Number {
        min: f64,
        max: f64,
        integer: bool,
    },
    /// Uno de los valores listados.
    Choice(&'static [&'static str]),
    /// Texto de hasta `max` caracteres, sin caracteres de control.
    Text {
        max: usize,
    },
    /// Uno de los valores que dicta el host en tiempo de ejecución (p. ej. los temas instalados).
    Dynamic,
}

/// Un ajuste del registro.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub id: &'static str,
    pub kind: Kind,
    pub sensitivity: Sensitivity,
    /// Qué es, para el modelo.
    pub description: &'static str,
    /// Lo mismo para la persona, en las tarjetas con la app en inglés. El modelo no lo lee.
    pub english: &'static str,
}

/// Todos los ajustes que el agente puede tocar.
pub const SPECS: &[Spec] = &[
    Spec {
        id: "language",
        kind: Kind::Choice(&["es", "en"]),
        sensitivity: Sensitivity::Immediate,
        description: "Idioma de la interfaz y de las respuestas de la revisión",
        english: "Language of the interface and of review answers",
    },
    Spec {
        id: "theme.default",
        kind: Kind::Dynamic,
        sensitivity: Sensitivity::Immediate,
        description: "Personaje (tema) del avatar, por su id",
        english: "Avatar character (theme), by its id",
    },
    Spec {
        id: "sounds.on",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Immediate,
        description: "Sonidos del avatar encendidos",
        english: "Avatar sounds on",
    },
    Spec {
        id: "sounds.volume",
        kind: Kind::Number {
            min: 0.0,
            max: 1.0,
            integer: false,
        },
        sensitivity: Sensitivity::Immediate,
        description: "Volumen de los sonidos del avatar (0 a 1)",
        english: "Volume of the avatar sounds (0 to 1)",
    },
    Spec {
        id: "motion.reduced",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Immediate,
        description: "Movimiento reducido en las animaciones",
        english: "Reduced motion in animations",
    },
    Spec {
        id: "panel.size",
        kind: Kind::Choice(&["compact", "normal", "large"]),
        sensitivity: Sensitivity::Immediate,
        description: "Tamaño de la ventana del panel",
        english: "Size of the panel window",
    },
    Spec {
        id: "listen.live",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Immediate,
        description: "Mostrar en el campo lo que se va entendiendo mientras se dicta",
        english: "Show what is being understood in the field while dictating",
    },
    Spec {
        id: "listen.silence_seconds",
        kind: Kind::Number {
            min: 0.0,
            max: 30.0,
            integer: true,
        },
        sensitivity: Sensitivity::Immediate,
        description: "Segundos de silencio que envían el mensaje dictado solo (0 lo desactiva)",
        english: "Seconds of silence that send the dictated message on their own (0 turns it off)",
    },
    Spec {
        id: "listen.ack",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Immediate,
        description: "Decir «te estoy escuchando» al oír la frase de activación",
        english: "Say “I'm listening to you” on hearing the wake phrase",
    },
    Spec {
        id: "listen.wake_phrase",
        kind: Kind::Text { max: 60 },
        sensitivity: Sensitivity::Immediate,
        description: "Frase que abre un mensaje en la escucha activa (vacía la desactiva)",
        english: "Phrase that opens a message in active listening (empty turns it off)",
    },
    Spec {
        id: "voice.speak_replies",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Immediate,
        description: "Leer en voz alta las respuestas del agente",
        english: "Read the agent's replies aloud",
    },
    Spec {
        id: "chat.kind",
        kind: Kind::Choice(&[
            "open_ai",
            "gemini",
            "ollama",
            "anthropic",
            "compatible",
            "chat_gpt",
        ]),
        sensitivity: Sensitivity::Confirm,
        description: "Familia de API del proveedor del chat",
        english: "API family of the chat provider",
    },
    Spec {
        id: "chat.model",
        kind: Kind::Text { max: 200 },
        sensitivity: Sensitivity::Confirm,
        description: "Modelo del chat",
        english: "Chat model",
    },
    Spec {
        id: "chat.base_url",
        kind: Kind::Text { max: 2048 },
        sensitivity: Sensitivity::Confirm,
        description: "URL base del proveedor del chat (vacía usa la de la familia)",
        english: "Base URL of the chat provider (empty uses the family's)",
    },
    Spec {
        id: "autostart",
        kind: Kind::Bool,
        sensitivity: Sensitivity::Confirm,
        description: "Iniciar Boetos junto con el sistema",
        english: "Start Boetos with the system",
    },
];

/// Valor que rige mientras nadie eligió otro. Coincide con los valores iniciales del panel;
/// sirve para «Deshacer» un ajuste de interfaz que nunca se había tocado.
pub fn default_value(id: &str) -> Option<Value> {
    Some(match id {
        "sounds.on" | "listen.live" | "listen.ack" => Value::Bool(true),
        "motion.reduced" | "voice.speak_replies" => Value::Bool(false),
        "sounds.volume" => Value::Number(Number::from_f64(0.5)?),
        "panel.size" => Value::String("normal".into()),
        "listen.silence_seconds" => Value::Number(Number::from(3)),
        "listen.wake_phrase" => Value::String("hola boetos".into()),
        _ => return None,
    })
}

/// El ajuste con ese id, si existe.
pub fn spec(id: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.id == id)
}

/// Motivo por el que un id está vedado para el agente, o `None` si no lo está.
///
/// Se evalúa antes que la búsqueda en [`SPECS`] para que el modelo reciba una negativa
/// clara y no «no existe» (que invitaría a probar otro nombre).
pub fn refusal(id: &str) -> Option<&'static str> {
    let lower = id.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    if has(&[
        "key",
        "clave",
        "secret",
        "token",
        "credential",
        "password",
        "session",
        "sesion",
    ]) {
        Some(
            "Las claves y credenciales las carga la persona; no podés leerlas ni cambiarlas. Usá open_settings para llevarla a la pestaña correspondiente.",
        )
    } else if lower.starts_with("web.") {
        Some("La búsqueda web solo la configura la persona en Ajustes → Web.")
    } else if has(&["autonom", "approval", "aproba"]) {
        Some("El nivel de aprobación solo lo cambia la persona.")
    } else if has(&[
        "retention",
        "retencion",
        "history",
        "historial",
        "delete",
        "borrar",
    ]) {
        Some("La retención y el borrado del historial solo los cambia la persona.")
    } else if has(&["profile", "perfil", "assign", "asign", "catalog"]) {
        Some("Los perfiles y las asignaciones de herramientas solo los cambia la persona.")
    } else {
        None
    }
}

/// Valida `value` contra el tipo del ajuste y lo devuelve normalizado (texto recortado,
/// enteros redondeados). `choices` son los valores válidos de un ajuste [`Kind::Dynamic`].
/// El `Err` es un texto en español para el modelo.
pub fn normalize(spec: &Spec, value: &Value, choices: &[String]) -> Result<Value, String> {
    match spec.kind {
        Kind::Bool => match value {
            Value::Bool(_) => Ok(value.clone()),
            Value::String(text) => match text.trim().to_lowercase().as_str() {
                "true" | "si" | "sí" | "on" => Ok(Value::Bool(true)),
                "false" | "no" | "off" => Ok(Value::Bool(false)),
                _ => Err(format!("«{}» admite true o false.", spec.id)),
            },
            _ => Err(format!("«{}» admite true o false.", spec.id)),
        },
        Kind::Number { min, max, integer } => {
            let number = match value {
                Value::Number(n) => n.as_f64(),
                Value::String(text) => text.trim().parse::<f64>().ok(),
                _ => None,
            }
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("«{}» admite un número entre {min} y {max}.", spec.id))?;
            if number < min || number > max {
                return Err(format!(
                    "«{}» admite un número entre {min} y {max}.",
                    spec.id
                ));
            }
            let number = if integer { number.round() } else { number };
            let json = if integer {
                Number::from(number as i64)
            } else {
                Number::from_f64(number).ok_or_else(|| "Número inválido.".to_owned())?
            };
            Ok(Value::Number(json))
        }
        Kind::Choice(options) => {
            let text = value.as_str().map(|t| t.trim().to_lowercase());
            match text.filter(|t| options.contains(&t.as_str())) {
                Some(text) => Ok(Value::String(text)),
                None => Err(format!(
                    "«{}» admite uno de: {}.",
                    spec.id,
                    options.join(", ")
                )),
            }
        }
        Kind::Text { max } => {
            let text = value
                .as_str()
                .ok_or_else(|| format!("«{}» admite un texto.", spec.id))?
                .trim();
            if text.chars().count() > max || text.chars().any(char::is_control) {
                return Err(format!(
                    "«{}» admite hasta {max} caracteres y sin saltos de línea.",
                    spec.id
                ));
            }
            Ok(Value::String(text.to_owned()))
        }
        Kind::Dynamic => {
            let text = value.as_str().map(str::trim);
            match text.filter(|t| choices.iter().any(|c| c == t)) {
                Some(text) => Ok(Value::String(text.to_owned())),
                None => Err(format!(
                    "«{}» admite uno de: {}.",
                    spec.id,
                    choices.join(", ")
                )),
            }
        }
    }
}

/// Valor legible para una tarjeta o un aviso: texto sin comillas, «sí»/«no», número tal cual.
pub fn display(value: &Value) -> String {
    match value {
        Value::Bool(true) => "sí".into(),
        Value::Bool(false) => "no".into(),
        Value::String(text) if text.is_empty() => "(vacío)".into(),
        Value::String(text) => text.clone(),
        Value::Null => "(sin definir)".into(),
        other => other.to_string(),
    }
}

/// Descripción de lo que admite un ajuste, para `get_settings`.
pub fn allowed(spec: &Spec, choices: &[String]) -> String {
    match spec.kind {
        Kind::Bool => "true | false".into(),
        Kind::Number { min, max, integer } => {
            format!(
                "{} entre {min} y {max}",
                if integer { "entero" } else { "número" }
            )
        }
        Kind::Choice(options) => options.join(" | "),
        Kind::Text { max } => format!("texto de hasta {max} caracteres"),
        Kind::Dynamic => choices.join(" | "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(id: &str, value: Value) -> Result<Value, String> {
        normalize(spec(id).unwrap(), &value, &["robot".into(), "alien".into()])
    }

    #[test]
    fn ids_are_unique_and_the_forbidden_ones_are_absent() {
        for (i, a) in SPECS.iter().enumerate() {
            assert!(SPECS[..i].iter().all(|b| b.id != a.id), "{}", a.id);
            assert!(refusal(a.id).is_none(), "{} no debería estar vedado", a.id);
        }
    }

    #[test]
    fn credentials_autonomy_retention_and_profiles_are_refused() {
        for id in [
            "chat.api_key",
            "provider.secret",
            "chatgpt.session",
            "autonomy",
            "orchestra.autonomy",
            "retention.days",
            "history.delete",
            "profiles.default",
            "catalog.assign",
        ] {
            assert!(refusal(id).is_some(), "{id}");
        }
    }

    #[test]
    fn booleans_accept_words() {
        assert_eq!(check("sounds.on", json!(false)), Ok(json!(false)));
        assert_eq!(check("sounds.on", json!("Sí")), Ok(json!(true)));
        assert!(check("sounds.on", json!(3)).is_err());
    }

    #[test]
    fn numbers_are_range_checked_and_rounded() {
        assert_eq!(check("sounds.volume", json!(0.25)), Ok(json!(0.25)));
        assert_eq!(check("sounds.volume", json!("0.5")), Ok(json!(0.5)));
        assert!(check("sounds.volume", json!(1.5)).is_err());
        assert!(check("sounds.volume", json!(null)).is_err());
        assert_eq!(check("listen.silence_seconds", json!(2.6)), Ok(json!(3)));
        assert!(check("listen.silence_seconds", json!(31)).is_err());
        assert!(check("listen.silence_seconds", json!(-1)).is_err());
    }

    #[test]
    fn choices_are_case_insensitive_and_closed() {
        assert_eq!(check("language", json!(" EN ")), Ok(json!("en")));
        assert!(check("language", json!("fr")).is_err());
        assert!(check("panel.size", json!("huge")).is_err());
    }

    #[test]
    fn text_is_trimmed_and_bounded() {
        assert_eq!(check("chat.model", json!("  gpt-x ")), Ok(json!("gpt-x")));
        assert!(check("chat.model", json!("a\nb")).is_err());
        assert!(check("listen.wake_phrase", json!("x".repeat(61))).is_err());
        assert_eq!(check("chat.base_url", json!("")), Ok(json!("")));
    }

    #[test]
    fn dynamic_values_come_from_the_host() {
        assert_eq!(check("theme.default", json!("alien")), Ok(json!("alien")));
        assert!(check("theme.default", json!("nadie")).is_err());
    }

    #[test]
    fn provider_and_autostart_changes_need_confirmation() {
        for id in ["chat.kind", "chat.model", "chat.base_url", "autostart"] {
            assert_eq!(spec(id).unwrap().sensitivity, Sensitivity::Confirm, "{id}");
        }
        for id in ["language", "sounds.volume", "theme.default", "panel.size"] {
            assert_eq!(
                spec(id).unwrap().sensitivity,
                Sensitivity::Immediate,
                "{id}"
            );
        }
    }
}

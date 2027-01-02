//! Ajustes de la interfaz que antes vivían solo en el almacenamiento del panel
//! (sonidos, movimiento reducido, tamaño del panel y escucha).
//!
//! El anfitrión guarda la copia que manda (`ui-settings.json` en el directorio de datos) para
//! que el agente pueda leerla y cambiarla aun cuando la ventana del panel no esté cargada. El
//! panel conserva su `localStorage` solo como caché de lectura inmediata (el avatar lo lee al
//! sonar): al abrirse pide estas claves, aplica las que el host tiene y le informa las que no.
//! Los valores se validan con el [`settings_registry`](crate::settings_registry).

use std::{path::PathBuf, sync::Mutex};

use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    contract::PANEL_LABEL,
    data_dir,
    settings_registry::{self, Sensitivity},
};

type Reply<T> = Result<T, &'static str>;

/// Dirección de la instancia SearXNG; solo la persona puede elegirla o apagarla.
/// Si lo dudoso del nivel Automático lo mira además un modelo; encendido si no se dijo nada.
pub const RISK_MODEL_REVIEW: &str = "risk.model_review";
pub const WEB_SEARCH_URL: &str = "web.search_url";
/// Explicit permission to send recovered chat data to a non-loopback chat provider.
pub const CHAT_MEMORY_CLOUD: &str = "chat_memory.allow_cloud";

/// Claves que este almacén guarda; el resto de los ajustes tiene su propio dueño.
pub const KEYS: &[&str] = &[
    "sounds.on",
    "sounds.volume",
    "motion.reduced",
    "panel.size",
    "listen.live",
    "listen.silence_seconds",
    "listen.ack",
    "listen.wake_phrase",
];

/// Copia del anfitrión de los ajustes de interfaz.
pub struct UiSettings {
    file: Option<PathBuf>,
    map: Mutex<Map<String, Value>>,
}

impl UiSettings {
    /// Lee el archivo si existe; un archivo roto o con claves ajenas empieza vacío o las ignora.
    pub fn open(file: Option<PathBuf>) -> Self {
        let mut map: Map<String, Value> = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        map.retain(|key, value| {
            if key == WEB_SEARCH_URL {
                return search_url(value).is_ok();
            }
            if key == CHAT_MEMORY_CLOUD {
                return value.is_boolean();
            }
            settings_registry::spec(key)
                .is_some_and(|spec| settings_registry::normalize(spec, value, &[]).is_ok())
                && KEYS.contains(&key.as_str())
        });
        Self {
            file,
            map: Mutex::new(map),
        }
    }

    /// El valor guardado de una clave, si lo hay.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.map.lock().ok()?.get(key).cloned()
    }

    /// Todo lo guardado, como objeto JSON.
    pub fn all(&self) -> Value {
        Value::Object(self.map.lock().map(|m| m.clone()).unwrap_or_default())
    }

    /// Valida y guarda `value` bajo `key`. `Err` con un texto para el modelo si la clave no
    /// es de este almacén o el valor no cumple; un fallo de disco se registra y el valor rige
    /// igual hasta cerrar la app.
    pub fn set(&self, key: &str, value: &Value) -> Result<Value, String> {
        if !KEYS.contains(&key) {
            return Err(format!("«{key}» no es un ajuste de interfaz."));
        }
        let spec = settings_registry::spec(key).ok_or_else(|| format!("«{key}» no existe."))?;
        debug_assert_eq!(spec.sensitivity, Sensitivity::Immediate);
        let value = settings_registry::normalize(spec, value, &[])?;
        let mut map = self
            .map
            .lock()
            .map_err(|_| "No se pudo guardar el ajuste.".to_owned())?;
        map.insert(key.to_owned(), value.clone());
        if let Some(file) = &self.file
            && let Err(error) = std::fs::write(
                file,
                serde_json::to_string_pretty(&*map).unwrap_or_else(|_| "{}".into()),
            )
        {
            log_warn!("ajustes de interfaz: no se pudo guardar: {error}");
        }
        Ok(value)
    }

    /// Guarda la instancia elegida por la persona antes de cambiar el destino
    /// activo. Ante `invalid` o `storage` el valor anterior sigue rigiendo.
    fn set_web(&self, value: &Value) -> Reply<()> {
        let value = search_url(value).map_err(|_| "invalid")?;
        self.set_person_choice(WEB_SEARCH_URL, value)
    }

    /// Persists a person-only choice before making it effective. The caller
    /// validates `value` for `key`; disk failure leaves the previous value.
    fn set_person_choice(&self, key: &str, value: Value) -> Reply<()> {
        let mut map = self.map.lock().map_err(|_| "storage")?;
        let mut next = map.clone();
        next.insert(key.to_owned(), value);
        if let Some(file) = &self.file {
            let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "storage")?;
            let temporary = file.with_extension("tmp");
            if let Err(error) =
                std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, file))
            {
                let _ = std::fs::remove_file(&temporary);
                log_warn!("ajustes de interfaz: no se pudo guardar la configuración web: {error}");
                return Err("storage");
            }
        }
        *map = next;
        Ok(())
    }
}

/// Normaliza texto de Ajustes: vacío apaga la búsqueda, o una URL válida la
/// limita a la instancia elegida. Rechaza tipos distintos de texto y URL inválidas.
fn search_url(value: &Value) -> Result<Value, String> {
    let address = value.as_str().ok_or("se necesita una dirección")?.trim();
    if !address.is_empty() {
        boetos_provider::web::configured_search(address)?;
    }
    Ok(Value::String(address.to_owned()))
}

/// Registra el almacén en el directorio de datos.
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let file = data_dir::resolve(app)?.join("ui-settings.json");
    app.manage(UiSettings::open(Some(file)));
    Ok(())
}

fn panel(window: &WebviewWindow) -> Reply<()> {
    if window.label() == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Lo que el host tiene guardado de los ajustes de interfaz (solo panel).
///
/// El panel aplica estas claves a su almacenamiento local al abrirse. Falla con `denied`
/// desde otra ventana.
#[tauri::command]
pub fn ui_settings_get(window: WebviewWindow, store: State<'_, UiSettings>) -> Reply<Value> {
    panel(&window)?;
    Ok(store.all())
}

/// El panel informa ajustes que la persona cambió a mano o que el host aún no tenía
/// (solo panel). `patch` es un objeto `clave → valor`; cada clave se valida y se ignoran
/// las ajenas o inválidas. El ajuste de búsqueda falla con `invalid` o `storage`
/// sin cambiar el servicio. Devuelve lo guardado. No emite evento.
#[tauri::command]
pub fn ui_settings_set(
    window: WebviewWindow,
    store: State<'_, UiSettings>,
    patch: Value,
) -> Reply<Value> {
    panel(&window)?;
    let Value::Object(patch) = patch else {
        return Err("invalid");
    };
    if let Some(value) = patch.get(WEB_SEARCH_URL) {
        store.set_web(value)?;
    }
    for key in [CHAT_MEMORY_CLOUD, RISK_MODEL_REVIEW] {
        if let Some(value) = patch.get(key) {
            if !value.is_boolean() {
                return Err("invalid");
            }
            store.set_person_choice(key, value.clone())?;
        }
    }
    for (key, value) in &patch {
        if key != WEB_SEARCH_URL
            && key != CHAT_MEMORY_CLOUD
            && key != RISK_MODEL_REVIEW
            && let Err(reason) = store.set(key, value)
        {
            log_warn!("ajustes de interfaz: se ignoró «{key}»: {reason}");
        }
    }
    Ok(store.all())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_validated_and_normalized() {
        let store = UiSettings::open(None);
        assert_eq!(store.set("sounds.volume", &json!("0.3")), Ok(json!(0.3)));
        assert_eq!(store.get("sounds.volume"), Some(json!(0.3)));
        assert!(store.set("sounds.volume", &json!(2)).is_err());
        assert_eq!(store.get("sounds.volume"), Some(json!(0.3)));
        assert!(store.set("language", &json!("en")).is_err());
        assert!(store.set("nadie", &json!(1)).is_err());
    }

    #[test]
    fn the_file_round_trips_and_drops_foreign_or_invalid_entries() {
        let dir = std::env::temp_dir().join(format!("boetos-ui-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ui-settings.json");
        let store = UiSettings::open(Some(file.clone()));
        store.set("panel.size", &json!("large")).unwrap();
        store.set("listen.silence_seconds", &json!(4)).unwrap();
        let endpoint = json!("http://127.0.0.1:8888");
        store.set_web(&endpoint).unwrap();
        assert!(
            store
                .set_web(&json!("http://user:pass@127.0.0.1:8888"))
                .is_err()
        );
        assert!(settings_registry::refusal(WEB_SEARCH_URL).is_some());
        let again = UiSettings::open(Some(file.clone()));
        assert_eq!(again.get("panel.size"), Some(json!("large")));
        assert_eq!(again.get("listen.silence_seconds"), Some(json!(4)));
        assert_eq!(again.get(WEB_SEARCH_URL), Some(endpoint));
        again.set_web(&json!("")).unwrap();
        assert_eq!(
            UiSettings::open(Some(file.clone())).get(WEB_SEARCH_URL),
            Some(json!(""))
        );
        std::fs::write(
            &file,
            r#"{"panel.size":"huge","chat.model":"x","sounds.on":true}"#,
        )
        .unwrap();
        let cleaned = UiSettings::open(Some(file));
        assert_eq!(cleaned.all(), json!({"sounds.on": true}));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Un fallo al persistir deja el destino anterior activo y devuelve error.
    #[test]
    fn web_search_settings_reject_a_disk_error_before_changing_the_service() {
        let dir = std::env::temp_dir().join(format!("boetos-ui-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ui-settings.json");
        let store = UiSettings::open(Some(file.clone()));
        let endpoint = json!("http://127.0.0.1:8888");
        store.set_web(&endpoint).unwrap();
        std::fs::create_dir(file.with_extension("tmp")).unwrap();
        assert_eq!(store.set_web(&json!("")), Err("storage"));
        assert_eq!(store.get(WEB_SEARCH_URL), Some(endpoint.clone()));
        assert_eq!(
            UiSettings::open(Some(file)).get(WEB_SEARCH_URL),
            Some(endpoint)
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

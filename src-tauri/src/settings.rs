//! Ajustes del proveedor y del idioma, sin secretos.
//!
//! Viven en las preferencias del repositorio SQLite compartido con las tareas
//! (`PreferencesRepository`): `language` es el idioma de salida y `provider` es
//! una sección JSON con el esquema de `ProviderSection`. La sección `shell` la
//! gestiona el host de otro modo y estos ajustes nunca la tocan. Las claves de
//! API no pasan por aquí: viven en el almacén del SO.

use std::time::Duration;

use boetos_provider::{OpenAiCompatible, OpenAiConfig, OutputMode};
use boetos_review::Language;
use boetos_tasks::{Preferences, PreferencesPatch};
use serde::{Deserialize, Serialize};

use crate::contract::{AppSettings, LanguageSetting, OutputModeSetting};

const MAX_REFERENCE_LENGTH: usize = 128;
const MAX_ENDPOINT_LENGTH: usize = 2048;
const MAX_MODEL_LENGTH: usize = 200;
const MIN_CONTEXT_WINDOW: u32 = 1024;
const MAX_CONTEXT_WINDOW: u32 = 10_000_000;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Contenido de `Preferences::provider`.
#[derive(Serialize, Deserialize)]
struct ProviderSection {
    provider_id: String,
    endpoint: String,
    model: String,
    context_window: u32,
    output_mode: OutputModeSetting,
    max_completion_tokens: u32,
}

fn language_code(language: LanguageSetting) -> &'static str {
    match language {
        LanguageSetting::Es => "es",
        LanguageSetting::En => "en",
    }
}

/// Parche que reemplaza `language` y `provider` y deja `shell` como está.
pub(crate) fn to_patch(settings: &AppSettings) -> PreferencesPatch {
    let section = ProviderSection {
        provider_id: settings.provider_id.clone(),
        endpoint: settings.endpoint.clone(),
        model: settings.model.clone(),
        context_window: settings.context_window,
        output_mode: settings.output_mode,
        max_completion_tokens: settings.max_completion_tokens,
    };
    PreferencesPatch {
        language: Some(language_code(settings.language).to_owned()),
        provider: serde_json::to_value(section).ok(),
        shell: None,
        retention: None,
        chat: None,
    }
}

/// `None` mientras no haya una sección `provider` completa. Un idioma que no sea
/// `en` (incluida una variante regional como `en-US`) se trata como español.
pub(crate) fn from_preferences(preferences: &Preferences) -> Option<AppSettings> {
    let section: ProviderSection = serde_json::from_value(preferences.provider.clone()).ok()?;
    let language = match preferences.language.split('-').next() {
        Some("en") => LanguageSetting::En,
        _ => LanguageSetting::Es,
    };
    Some(AppSettings {
        provider_id: section.provider_id,
        endpoint: section.endpoint,
        model: section.model,
        context_window: section.context_window,
        output_mode: section.output_mode,
        max_completion_tokens: section.max_completion_tokens,
        language,
    })
}
pub(crate) fn language(setting: LanguageSetting) -> Language {
    match setting {
        LanguageSetting::Es => Language::Spanish,
        LanguageSetting::En => Language::English,
    }
}

/// Configuración del cliente para estos ajustes; la clave se entrega aparte.
pub(crate) fn provider_config(settings: &AppSettings) -> OpenAiConfig {
    OpenAiConfig {
        endpoint: settings.endpoint.clone(),
        provider_id: settings.provider_id.clone(),
        model: settings.model.clone(),
        context_window: settings.context_window,
        output_mode: match settings.output_mode {
            OutputModeSetting::JsonSchema => OutputMode::JsonSchema,
            OutputModeSetting::JsonText => OutputMode::JsonText,
        },
        max_completion_tokens: settings.max_completion_tokens,
        include_usage: true,
        idle_timeout: IDLE_TIMEOUT,
    }
}

/// Devuelve los ajustes normalizados (sin espacios sobrantes) o `None` si no son válidos.
///
/// El destino se valida con el mismo constructor que usará la revisión (HTTPS sin
/// credenciales ni query, o `http` solo en loopback literal); no usa la red.
pub(crate) fn validate(settings: &AppSettings) -> Option<AppSettings> {
    let settings = AppSettings {
        provider_id: settings.provider_id.trim().to_owned(),
        endpoint: settings.endpoint.trim().to_owned(),
        model: settings.model.trim().to_owned(),
        ..settings.clone()
    };
    let reference_ok = !settings.provider_id.is_empty()
        && settings.provider_id.len() <= MAX_REFERENCE_LENGTH
        && settings.provider_id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        });
    let model_ok = !settings.model.is_empty()
        && settings.model.len() <= MAX_MODEL_LENGTH
        && !settings.model.chars().any(char::is_control);
    let limits_ok = (MIN_CONTEXT_WINDOW..=MAX_CONTEXT_WINDOW).contains(&settings.context_window)
        && settings.max_completion_tokens > 0
        && settings.max_completion_tokens < settings.context_window;
    if !(reference_ok && model_ok && limits_ok)
        || settings.endpoint.is_empty()
        || settings.endpoint.len() > MAX_ENDPOINT_LENGTH
    {
        return None;
    }
    // Una clave de relleno cubre el requisito de credencial de los destinos remotos.
    OpenAiCompatible::new(provider_config(&settings), Some("validation-only")).ok()?;
    Some(settings)
}

#[cfg(test)]
pub(crate) fn sample() -> AppSettings {
    AppSettings {
        provider_id: "provider-1".into(),
        endpoint: "https://api.example.test/v1/chat/completions".into(),
        model: "model-test".into(),
        context_window: 16_000,
        output_mode: OutputModeSetting::JsonSchema,
        max_completion_tokens: 2_000,
        language: LanguageSetting::Es,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected(change: impl FnOnce(&mut AppSettings)) -> bool {
        let mut settings = sample();
        change(&mut settings);
        validate(&settings).is_none()
    }

    #[test]
    fn accepts_https_and_loopback_http_and_trims_text() {
        let mut settings = sample();
        settings.model = "  model-test \n".into();
        assert_eq!(validate(&settings).unwrap().model, "model-test");
        settings.endpoint = "http://127.0.0.1:8080/v1/chat/completions".into();
        assert!(validate(&settings).is_some());
        settings.endpoint = "http://[::1]:8080/v1/chat/completions".into();
        assert!(validate(&settings).is_some());
    }

    #[test]
    fn rejects_unsafe_or_incoherent_settings() {
        assert!(rejected(
            |s| s.endpoint = "http://api.example.test/v1".into()
        ));
        assert!(rejected(
            |s| s.endpoint = "https://user:pass@api.example.test/v1".into()
        ));
        assert!(rejected(
            |s| s.endpoint = "https://api.example.test/v1?key=1".into()
        ));
        assert!(rejected(|s| s.endpoint = "ftp://127.0.0.1/v1".into()));
        assert!(rejected(|s| s.endpoint = "no es una url".into()));
        assert!(rejected(|s| s.endpoint.clear()));
        assert!(rejected(|s| s.model = "   ".into()));
        assert!(rejected(|s| s.provider_id = "Provider/1".into()));
        assert!(rejected(|s| s.provider_id.clear()));
        assert!(rejected(|s| s.context_window = 100));
        assert!(rejected(|s| s.max_completion_tokens = 0));
        assert!(rejected(|s| s.max_completion_tokens = s.context_window));
    }

    #[tokio::test]
    async fn preferences_round_trip_and_leave_the_shell_section_alone() {
        use boetos_tasks::{MemoryRepository, PreferencesRepository};
        let repository = MemoryRepository::default();
        assert_eq!(from_preferences(&repository.load().await.unwrap()), None);
        repository
            .update(&PreferencesPatch {
                shell: Some(serde_json::json!({ "place": "top-left" })),
                ..PreferencesPatch::default()
            })
            .await
            .unwrap();
        let mut settings = sample();
        settings.language = LanguageSetting::En;
        let saved = repository.update(&to_patch(&settings)).await.unwrap();
        assert_eq!(saved.language, "en");
        assert_eq!(from_preferences(&saved), Some(settings));
        assert_eq!(saved.shell, serde_json::json!({ "place": "top-left" }));
        // Una sección incompleta o de otra forma equivale a «sin configurar».
        let broken = Preferences {
            provider: serde_json::json!({ "model": "solo-modelo" }),
            ..saved
        };
        assert_eq!(from_preferences(&broken), None);
    }
}

//! Textos que dibuja el sistema operativo (menús, bandeja y avisos), en el idioma de Ajustes.
//!
//! La interfaz tiene sus propias tablas en `src/shared/locales`.

use std::sync::atomic::{AtomicBool, Ordering};

/// Limita el texto a `max` caracteres Unicode, con un «…» adicional si tuvo que recortarlo.
pub(crate) fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// Idioma vigente. Es del proceso, como los menús: lo fija [`set_language`].
static ENGLISH: AtomicBool = AtomicBool::new(false);

macro_rules! texts {
    ($($name:ident: $es:literal, $en:literal;)*) => {
        /// Cada texto lleva sus dos versiones juntas: agregar uno sin traducir no compila.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Text { $($name),* }

        impl Text {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$name),*];

            const fn pair(self) -> (&'static str, &'static str) {
                match self { $(Self::$name => ($es, $en)),* }
            }
        }
    };
}

texts! {
    OpenPanel: "Abrir panel", "Open panel";
    Workflows: "Workflows", "Workflows";
    ToggleAvatar: "Mostrar u ocultar avatar", "Show or hide avatar";
    HideAvatar: "Ocultar avatar", "Hide avatar";
    MoveAvatar: "Mover avatar", "Move avatar";
    TopLeft: "Arriba a la izquierda", "Top left";
    TopRight: "Arriba a la derecha", "Top right";
    BottomLeft: "Abajo a la izquierda", "Bottom left";
    BottomRight: "Abajo a la derecha", "Bottom right";
    Center: "Centro del monitor activo", "Center of the active monitor";
    ResetPosition: "Restablecer posición", "Reset position";
    AvatarSize: "Tamaño del avatar", "Avatar size";
    CancelReview: "Cancelar la revisión en curso", "Cancel the review in progress";
    Exit: "Salir de Boetos", "Quit Boetos";
    ToggleObserve: "Pausar o retomar la observación", "Pause or resume observing";
    Review: "Revisión de cambios", "Change review";
    Idle: "Listo", "Ready";
    Queued: "En cola", "Queued";
    Running: "En ejecución", "Running";
    Cancelling: "Cancelando", "Cancelling";
    Completed: "Completado", "Completed";
    Failed: "Fallido", "Failed";
    Cancelled: "Cancelado", "Cancelled";
    Interrupted: "Interrumpido", "Interrupted";
    AgentFailed: "Un agente falló", "An agent failed";
    ScheduleMissed: "Automatización omitida", "Automation skipped";
    ScheduleBusy: "no había cupo de ejecuciones", "no execution slot was available";
    ScheduleHourLimit: "se alcanzó el tope horario", "the hourly limit was reached";
    ScheduleStorage: "el almacenamiento no estaba disponible", "storage was unavailable";
    ScheduleWorkflowLimit: "se alcanzó un límite del workflow", "a workflow limit was reached";
    ScheduleDeadline: "venció el plazo para iniciarla", "the time to start it expired";
    WatchWarning: "Aviso de carpeta vigilada", "Watched folder notice";
    WatchUnavailable: "Carpeta vigilada no disponible; no se generaron eventos.", "Watched folder is unavailable; no events were generated.";
    WatchScanLimit: "No se pudo completar la lectura; se superó el tope de entradas", "The scan could not be completed; the entry limit was exceeded";
    WatchOverflow: "Eventos descartados porque se llenó la cola", "Events dropped because the queue was full";
    WatchInvalid: "Eventos descartados porque el workflow no pudo aceptarlos", "Events dropped because the workflow could not accept them";
    BriefingTitle: "Resumen de la mañana", "Morning briefing";
    BriefingReady: "Hay novedades para hoy.", "There is news for today.";
    SignInAgain: "Hay que iniciar sesión otra vez", "You need to sign in again";
    SignInAgainHow: "La sesión de un servidor MCP venció y un workflow no pudo usarlo. Pedile a Boetos en el chat que vuelva a iniciar sesión en:", "An MCP server session expired and a workflow could not use it. Ask Boetos in the chat to sign in again to:";
    AgentNeedsPermission: "Un agente necesita tu permiso", "An agent needs your permission";
    WebPageRead: "Se leyó la página.", "The page was read.";
    WebNoResults: "No hubo resultados.", "No results were found.";
    WebResults: "Se recibieron resultados de búsqueda.", "Search results were received.";
    WebRejected: "Rechazaste la operación web. No se hizo el pedido.", "You declined the web request. Nothing was sent.";
    WebSearchChanged: "Cambió o se apagó el servicio de búsqueda; no se envió la consulta.", "Search was turned off or its service changed. The query was not sent.";
    WebFailed: "No se pudo completar la operación web.", "The web request could not be completed.";
}

impl Text {
    /// El texto en el idioma vigente.
    pub(crate) fn get(self) -> &'static str {
        self.within(language())
    }

    fn within(self, language: &str) -> &'static str {
        let (es, en) = self.pair();
        if is_english(language) { en } else { es }
    }
}

/// Una preferencia guardada (`en`, `en-US`…) es inglés o, si no, español, como en toda la app.
fn is_english(language: &str) -> bool {
    language.split('-').next() == Some("en")
}

/// `true` si el host habla en inglés; es lo que esperan las funciones de `cards`.
pub(crate) fn english() -> bool {
    language() == "en"
}

/// Idioma vigente del host: `es` o `en`.
pub(crate) fn language() -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) {
        "en"
    } else {
        "es"
    }
}

/// Fija el idioma del host desde la preferencia guardada.
pub(crate) fn set_language(language: &str) {
    ENGLISH.store(is_english(language), Ordering::Relaxed);
}

/// Idioma para un perfil nuevo: español si el sistema está en español; si no, inglés.
pub(crate) fn system_language() -> &'static str {
    #[cfg(target_os = "windows")]
    let spanish = {
        // SAFETY: no recibe argumentos ni devuelve memoria.
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        // Los 10 bits bajos son el idioma, sin la región; 0x0A es español.
        id & 0x3ff == 0x0a
    };
    #[cfg(target_os = "macos")]
    let spanish = objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|language| language.to_string().starts_with("es"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let spanish = true;
    if spanish { "es" } else { "en" }
}

/// Texto del aviso sobre `name`, su vencimiento Unix `at` y el motivo del planificador.
pub(crate) fn schedule_miss(name: &str, at: u64, reason: &str) -> String {
    let reason = match reason {
        "busy" => Text::ScheduleBusy,
        "hour_limit" => Text::ScheduleHourLimit,
        "storage" => Text::ScheduleStorage,
        "workflow_limit" => Text::ScheduleWorkflowLimit,
        _ => Text::ScheduleDeadline,
    };
    format!(
        "{name} · {} · {}",
        boetos_tasks::local_time(at),
        reason.get()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_exists_in_both_languages() {
        for text in Text::ALL {
            let (es, en) = text.pair();
            assert!(!es.trim().is_empty() && !en.trim().is_empty(), "{text:?}");
            // «Workflows» es el nombre de la ventana en los dos idiomas.
            assert!(
                es != en || *text == Text::Workflows,
                "{text:?} sin traducir"
            );
        }
    }

    // Sin tocar el idioma del proceso, que comparten las demás pruebas.
    #[test]
    fn texts_follow_the_saved_language() {
        for (saved, expected) in [
            ("en", "Open panel"),
            ("es-AR", "Abrir panel"),
            ("en-US", "Open panel"),
            ("fr", "Abrir panel"),
        ] {
            assert_eq!(Text::OpenPanel.within(saved), expected, "{saved}");
        }
        assert!(["es", "en"].contains(&system_language()));
    }
}

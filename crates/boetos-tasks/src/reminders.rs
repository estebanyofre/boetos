//! Recordatorios de una sola vez y la hora local con la que la persona los pide.

use chrono::{Local, NaiveDateTime, TimeZone};

/// Texto más largo de un recordatorio, en caracteres.
pub const MAX_REMINDER_CHARS: usize = 240;
/// Con cuánta anticipación como máximo se puede pedir, en segundos (dos años).
const MAX_AHEAD_SECS: u64 = 2 * 366 * 24 * 3600;
const FORMAT: &str = "%Y-%m-%d %H:%M";

/// Un recordatorio que todavía no se avisó.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    /// Creciente y sin reutilizar: identifica también la alarma del teléfono.
    pub id: u32,
    pub text: String,
    /// Cuándo suena, en segundos Unix.
    pub at: u64,
    /// Su hora pasó sin que se pudiera avisar.
    pub lost: bool,
}

/// Lee `AAAA-MM-DD HH:MM` (o con `T`) en la hora local de la PC. `None` si no se entiende, no
/// existe por un cambio de horario, ya pasó o está a más de dos años de `now` (segundos Unix).
pub fn parse_reminder_time(text: &str, now: u64) -> Option<u64> {
    let text = text.trim().replacen('T', " ", 1);
    let naive = NaiveDateTime::parse_from_str(&text, FORMAT).ok()?;
    let at = Local.from_local_datetime(&naive).earliest()?.timestamp();
    let at = u64::try_from(at).ok()?;
    (at > now && at - now <= MAX_AHEAD_SECS).then_some(at)
}

/// `seconds` (Unix) en hora local, con el formato que entiende [`parse_reminder_time`].
pub fn local_time(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|s| Local.timestamp_opt(s, 0).earliest())
        .map_or_else(String::new, |time| time.format(FORMAT).to_string())
}

/// La hora local de `seconds` con el día de la semana y el desfase, para el prompt.
pub fn local_clock(seconds: u64) -> String {
    let day = i64::try_from(seconds)
        .ok()
        .and_then(|s| Local.timestamp_opt(s, 0).earliest());
    day.map_or_else(String::new, |time| {
        const DAYS: [&str; 7] = [
            "lunes",
            "martes",
            "miércoles",
            "jueves",
            "viernes",
            "sábado",
            "domingo",
        ];
        let weekday = chrono::Datelike::weekday(&time).num_days_from_monday() as usize;
        format!(
            "{} {} (UTC{})",
            DAYS[weekday],
            time.format(FORMAT),
            time.format("%:z")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_times_go_and_come_back() {
        let now = 1_800_000_000;
        let at = parse_reminder_time(&local_time(now + 3600), now).unwrap();
        // El formato corta los segundos.
        assert!(at <= now + 3600 && now + 3600 - at < 60);
        assert_eq!(
            parse_reminder_time(&local_time(now + 3600).replace(' ', "T"), now),
            Some(at)
        );
        for bad in [
            "",
            "9:00",
            "mañana",
            "2027-13-01 09:00",
            &local_time(now - 3600),
        ] {
            assert_eq!(parse_reminder_time(bad, now), None, "{bad}");
        }
        assert_eq!(
            parse_reminder_time(&local_time(now + 3 * 366 * 24 * 3600), now),
            None
        );
        assert!(local_clock(now).contains("(UTC"));
    }
}

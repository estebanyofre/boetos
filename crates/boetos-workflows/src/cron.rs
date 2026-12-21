//! Expresiones cron compartidas por automatizaciones y workflows.
//!
//! Se aceptan **5 campos** (`min hora día mes díaSemana`) o **6** (`seg min hora día mes
//! díaSemana`, con los segundos primero). Cada campo admite `*`, un valor, un rango `a-b`,
//! una lista `a,b,c` y pasos `*/n`, `a-b/n` y `a/n`; los meses y los días de la semana pueden
//! escribirse con su nombre en inglés (`jan`, `mon`…). El día de la semana va de 0 a 7
//! (0 y 7 son domingo). Si se restringen a la vez el día del mes y el de la semana, basta que
//! se cumpla uno de los dos, como en cron clásico.
//!
//! Las horas son las **locales** de la máquina. Un horario que no existe ese día (salto de
//! horario de verano) se omite.
//!
//! Este módulo no usa Tokio, SQLite ni Tauri: es lógica pura de fechas.

use std::{collections::BTreeSet, str::FromStr};

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};

/// Por qué una expresión no es válida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronError {
    /// No tiene 5 o 6 campos.
    FieldCount,
    /// Un campo no se puede leer o está fuera de rango.
    Field,
}

/// Un horario cron ya leído.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedule {
    seconds: BTreeSet<u32>,
    minutes: BTreeSet<u32>,
    hours: BTreeSet<u32>,
    days: BTreeSet<u32>,
    months: BTreeSet<u32>,
    weekdays: BTreeSet<u32>,
    /// Si el día del mes o el de la semana vienen restringidos (para la regla «uno u otro»).
    days_restricted: bool,
    weekdays_restricted: bool,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Lee un valor o un nombre (`jan`, `mon`) de un campo.
fn value(text: &str, names: &[&str], first_name: u32) -> Result<u32, CronError> {
    if let Ok(number) = text.parse::<u32>() {
        return Ok(number);
    }
    let lower = text.to_ascii_lowercase();
    names
        .iter()
        .position(|name| *name == lower)
        .map(|index| index as u32 + first_name)
        .ok_or(CronError::Field)
}

/// Lee un campo y devuelve sus valores y si venía restringido (no era `*`).
fn field(
    text: &str,
    min: u32,
    max: u32,
    names: &[&str],
    first_name: u32,
) -> Result<(BTreeSet<u32>, bool), CronError> {
    let mut out = BTreeSet::new();
    let mut restricted = false;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u32>().map_err(|_| CronError::Field)?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(CronError::Field);
        }
        let (from, to) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (value(a, names, first_name)?, value(b, names, first_name)?)
        } else {
            let single = value(range, names, first_name)?;
            // `a/n` significa «desde a, cada n, hasta el final».
            (single, if part.contains('/') { max } else { single })
        };
        if range != "*" || step != 1 {
            restricted = true;
        }
        if from < min || to > max || from > to {
            return Err(CronError::Field);
        }
        out.extend((from..=to).step_by(step as usize));
    }
    Ok((out, restricted))
}

impl FromStr for CronSchedule {
    type Err = CronError;

    fn from_str(text: &str) -> Result<Self, CronError> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        let (sec, rest) = match parts.len() {
            5 => ("0", &parts[..]),
            6 => (parts[0], &parts[1..]),
            _ => return Err(CronError::FieldCount),
        };
        let (seconds, _) = field(sec, 0, 59, &[], 0)?;
        let (minutes, _) = field(rest[0], 0, 59, &[], 0)?;
        let (hours, _) = field(rest[1], 0, 23, &[], 0)?;
        let (days, days_restricted) = field(rest[2], 1, 31, &[], 1)?;
        let (months, _) = field(rest[3], 1, 12, &MONTHS, 1)?;
        let (mut weekdays, weekdays_restricted) = field(rest[4], 0, 7, &WEEKDAYS, 0)?;
        if weekdays.remove(&7) {
            weekdays.insert(0);
        }
        Ok(Self {
            seconds,
            minutes,
            hours,
            days,
            months,
            weekdays,
            days_restricted,
            weekdays_restricted,
        })
    }
}

impl CronSchedule {
    /// `true` si el día cumple las reglas de día del mes y de día de la semana.
    fn day_matches(&self, date: NaiveDate) -> bool {
        let day = self.days.contains(&date.day());
        let weekday = self
            .weekdays
            .contains(&date.weekday().num_days_from_sunday());
        match (self.days_restricted, self.weekdays_restricted) {
            (true, true) => day || weekday,
            (true, false) => day,
            (false, true) => weekday,
            (false, false) => true,
        }
    }

    /// Primer instante local **estrictamente posterior** a `after` (segundos Unix) que cumple
    /// el horario, o `None` si no hay ninguno en los próximos años.
    pub fn next_after(&self, after: u64) -> Option<u64> {
        let start = Local
            .timestamp_opt(i64::try_from(after).ok()?, 0)
            .single()?;
        let mut at = start.naive_local().with_nanosecond(0)? + Duration::seconds(1);
        let limit = at + Duration::days(366 * 5);
        while at <= limit {
            if !self.months.contains(&at.month()) {
                at = first_of_next_month(at)?;
            } else if !self.day_matches(at.date()) {
                at = at.date().succ_opt()?.and_hms_opt(0, 0, 0)?;
            } else if !self.hours.contains(&at.hour()) {
                at = at.with_minute(0)?.with_second(0)? + Duration::hours(1);
            } else if !self.minutes.contains(&at.minute()) {
                at = at.with_second(0)? + Duration::minutes(1);
            } else if !self.seconds.contains(&at.second()) {
                at += Duration::seconds(1);
            } else {
                // Un horario que no existe (salto de verano) se omite y se sigue buscando.
                if let Some(local) = Local.from_local_datetime(&at).earliest() {
                    let unix = u64::try_from(local.timestamp()).ok()?;
                    if unix > after {
                        return Some(unix);
                    }
                }
                at += Duration::seconds(1);
            }
        }
        None
    }

    /// Separación mínima, en segundos, entre disparos consecutivos dentro de los próximos
    /// `samples` disparos desde `after`. `None` si el horario casi no dispara.
    pub fn min_gap_secs(&self, after: u64, samples: usize) -> Option<u64> {
        let mut previous = self.next_after(after)?;
        let mut smallest = None;
        for _ in 0..samples {
            let Some(next) = self.next_after(previous) else {
                break;
            };
            smallest = Some(smallest.map_or(next - previous, |s: u64| s.min(next - previous)));
            previous = next;
        }
        smallest.or(Some(u64::MAX))
    }
}

fn first_of_next_month(at: NaiveDateTime) -> Option<NaiveDateTime> {
    let (year, month) = if at.month() == 12 {
        (at.year() + 1, 1)
    } else {
        (at.year(), at.month() + 1)
    };
    NaiveDate::from_ymd_opt(year, month, 1)?.and_hms_opt(0, 0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> u64 {
        let naive = NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, s)
            .unwrap();
        Local
            .from_local_datetime(&naive)
            .earliest()
            .unwrap()
            .timestamp() as u64
    }

    fn next(expr: &str, after: u64) -> u64 {
        expr.parse::<CronSchedule>()
            .unwrap()
            .next_after(after)
            .unwrap()
    }

    #[test]
    fn six_fields_put_seconds_first() {
        // «1 0 1 * * *»: todos los días a la 01:00:01.
        assert_eq!(
            next("1 0 1 * * *", local(2026, 12, 19, 0, 0, 0)),
            local(2026, 12, 19, 1, 0, 1)
        );
        assert_eq!(
            next("1 0 1 * * *", local(2026, 12, 19, 1, 0, 1)),
            local(2026, 12, 20, 1, 0, 1)
        );
    }

    #[test]
    fn five_fields_fire_on_second_zero() {
        assert_eq!(
            next("30 9 * * *", local(2026, 12, 19, 9, 30, 0)),
            local(2026, 12, 20, 9, 30, 0)
        );
        assert_eq!(
            next("*/15 * * * *", local(2026, 12, 19, 10, 7, 12)),
            local(2026, 12, 19, 10, 15, 0)
        );
    }

    #[test]
    fn ranges_lists_steps_and_names() {
        // Lunes a viernes a las 9 y a las 18.
        assert_eq!(
            next("0 9,18 * * mon-fri", local(2026, 12, 18, 18, 0, 0)),
            local(2026, 12, 21, 9, 0, 0)
        );
        assert_eq!(
            next("0 0 1 jan *", local(2026, 12, 19, 0, 0, 0)),
            local(2027, 1, 1, 0, 0, 0)
        );
        assert_eq!(
            next("0 0 * * 7", local(2026, 12, 19, 0, 0, 0)),
            next("0 0 * * 0", local(2026, 12, 19, 0, 0, 0))
        );
        assert_eq!(
            next("10-20/5 * * * * *", local(2026, 12, 19, 10, 0, 12)),
            local(2026, 12, 19, 10, 0, 15)
        );
    }

    #[test]
    fn day_of_month_or_day_of_week_when_both_are_restricted() {
        // El 1 de cada mes o los lunes: el lunes 21 de diciembre llega antes que el 1 de enero.
        assert_eq!(
            next("0 0 1 * mon", local(2026, 12, 19, 0, 0, 0)),
            local(2026, 12, 21, 0, 0, 0)
        );
    }

    #[test]
    fn invalid_expressions_are_rejected() {
        for bad in [
            "",
            "* * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "*/0 * * * *",
            "a b c d e",
            "5-1 * * * *",
            "* * * * * * *",
        ] {
            assert!(bad.parse::<CronSchedule>().is_err(), "{bad}");
        }
    }

    #[test]
    fn min_gap_catches_expressions_that_fire_too_often() {
        let now = local(2026, 12, 19, 10, 0, 0);
        let gap = |e: &str| {
            e.parse::<CronSchedule>()
                .unwrap()
                .min_gap_secs(now, 50)
                .unwrap()
        };
        assert_eq!(gap("* * * * *"), 60);
        assert_eq!(gap("*/30 * * * * *"), 30);
        assert_eq!(gap("0,10 * * * * *"), 10);
        assert!(gap("0 9 * * *") >= 86_400 - 3_600);
    }

    #[test]
    fn an_impossible_date_has_no_next_run() {
        // 31 de febrero.
        let schedule: CronSchedule = "0 0 31 2 *".parse().unwrap();
        assert_eq!(schedule.next_after(local(2026, 12, 19, 0, 0, 0)), None);
    }
}

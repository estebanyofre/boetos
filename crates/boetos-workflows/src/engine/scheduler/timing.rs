//! Decide qué fechas vencidas se pueden ejecutar en este tick.

use serde::Deserialize;

/// Máximo de disparos cron que se recuperan por trigger después de una ausencia.
const MAX_CATCHUP: usize = 10;

/// Política guardada en `trigger.schedule`.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Catchup {
    Skip,
    #[default]
    Once,
    All,
}

/// Fechas vencidas y primera fecha futura, todas en segundos Unix.
pub struct Due {
    pub fire: Vec<u64>,
    pub next: Option<u64>,
}

/// Selecciona fechas cron a partir de `persisted`, la primera sin procesar.
/// Si `recovering`, aplica `catchup` a fechas estrictamente anteriores a
/// `now`. `next_after` debe devolver fechas estrictamente posteriores a su
/// argumento, o `None` si ya no hay fechas.
pub fn cron_due(
    persisted: Option<u64>,
    now: u64,
    recovering: bool,
    catchup: Catchup,
    next_after: impl Fn(u64) -> Option<u64>,
) -> Due {
    let mut fire = Vec::new();
    let Some(first) = persisted else {
        return Due {
            fire,
            next: next_after(now),
        };
    };
    if first > now {
        return Due {
            fire,
            next: Some(first),
        };
    }
    if first == now || !recovering || matches!(catchup, Catchup::Once) {
        fire.push(first);
    } else if matches!(catchup, Catchup::All) {
        let mut candidate = Some(first);
        while let Some(at) = candidate.filter(|at| *at <= now) {
            fire.push(at);
            if fire.len() == MAX_CATCHUP {
                break;
            }
            candidate = next_after(at).filter(|next| *next > at);
        }
    } else if next_after(now.saturating_sub(1)) == Some(now) {
        fire.push(now);
    }
    Due {
        fire,
        next: next_after(now),
    }
}

/// En intervalos y sondeos no se recuperan todas las vueltas: hay a lo sumo una
/// al volver. El próximo vencimiento se cuenta a partir de esa medición o run.
/// Con `immediate` (sondeos), la primera medición es en el próximo tick, para
/// cear el valor apenas se activa; los intervalos esperan un período.
pub fn interval_due(persisted: Option<u64>, now: u64, seconds: u64, immediate: bool) -> Due {
    match persisted {
        Some(at) if at > now => Due {
            fire: Vec::new(),
            next: Some(at),
        },
        Some(at) => Due {
            fire: vec![at],
            next: now.checked_add(seconds),
        },
        None if immediate => Due {
            fire: vec![now],
            next: now.checked_add(seconds),
        },
        None => Due {
            fire: Vec::new(),
            next: now.checked_add(seconds),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Horario sintético minuto a minuto, sin depender de la zona local del test.
    fn minute(at: u64) -> Option<u64> {
        Some((at / 60 + 1) * 60)
    }

    #[test]
    fn catchup_can_skip_fire_once_or_fire_at_most_ten_times() {
        let now = 3_630;
        let skipped = cron_due(Some(60), now, true, Catchup::Skip, minute);
        let once = cron_due(Some(60), now, true, Catchup::Once, minute);
        let all = cron_due(Some(60), now, true, Catchup::All, minute);
        assert!(skipped.fire.is_empty());
        assert_eq!(once.fire, [60]);
        assert_eq!(all.fire, (1..=10).map(|n| n * 60).collect::<Vec<_>>());
        assert_eq!([skipped.next, once.next, all.next], [Some(3_660); 3]);
    }

    #[test]
    fn a_tick_in_the_current_minute_is_not_a_missed_schedule() {
        assert_eq!(
            cron_due(Some(60), 77, false, Catchup::Skip, minute).fire,
            [60]
        );
        assert_eq!(
            cron_due(Some(60), 120, true, Catchup::Skip, minute).fire,
            [120]
        );
    }

    #[test]
    fn interval_starts_its_next_period_from_the_current_tick() {
        assert_eq!(interval_due(None, 120, 60, false).next, Some(180));
        assert!(interval_due(None, 120, 60, false).fire.is_empty());
        // Un sondeo mide en el próximo tick, para cear el valor al activarse.
        assert_eq!(interval_due(None, 120, 60, true).fire, [120]);
        let due = interval_due(Some(180), 3_600, 60, true);
        assert_eq!(due.fire, [180]);
        assert_eq!(due.next, Some(3_660));
    }
}

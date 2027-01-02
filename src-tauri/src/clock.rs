use std::time::{SystemTime, UNIX_EPOCH};

/// Da los segundos transcurridos desde el epoch de Unix para guardar marcas de tiempo.
/// Devuelve cero si el reloj del sistema está antes del epoch.
pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

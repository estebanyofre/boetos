//! Persistencia de recordatorios.
use super::*;
use crate::{MAX_REMINDER_CHARS, Reminder};

/// Cuánto tarde puede sonar uno que venció con la app cerrada, en segundos.
const LATE_SECS: u64 = 24 * 3600;
/// Pendientes como máximo: es lo que viaja a un teléfono.
const MAX_PENDING: u32 = 100;

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: r.get(0)?,
        text: r.get(1)?,
        at: r.get(2)?,
    })
}

impl SqliteRepository {
    /// Guarda un recordatorio para `at` (segundos Unix). `InvalidInput` con el texto vacío o
    /// largo; `RequestConflict` si ya hay demasiados pendientes.
    pub async fn create_reminder(
        &self,
        text: String,
        at: u64,
        now: u64,
    ) -> Result<Reminder, RepositoryError> {
        let text = text.trim().to_owned();
        if text.is_empty() || text.chars().count() > MAX_REMINDER_CHARS {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let pending: u32 = db
                .query_row(
                    "SELECT count(*) FROM reminder WHERE fired_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(storage)?;
            if pending >= MAX_PENDING {
                return Err(RepositoryError::RequestConflict);
            }
            db.execute(
                "INSERT INTO reminder(text,at,created_at) VALUES(?,?,?)",
                params![text, at, now],
            )
            .map_err(storage)?;
            let id = u32::try_from(db.last_insert_rowid())
                .map_err(|_| RepositoryError::RequestConflict)?;
            Ok(Reminder { id, text, at })
        })
        .await
    }

    /// Los que todavía no sonaron, el más próximo primero.
    pub async fn pending_reminders(&self) -> Result<Vec<Reminder>, RepositoryError> {
        self.read(|db| {
            db.prepare("SELECT id,text,at FROM reminder WHERE fired_at IS NULL ORDER BY at,id")
                .map_err(storage)?
                .query_map([], row)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Marca como sonados los vencidos a `now` y devuelve los que hay que avisar: los de más de
    /// un día de atraso se dan por perdidos.
    pub async fn take_due_reminders(&self, now: u64) -> Result<Vec<Reminder>, RepositoryError> {
        self.write(move |db| {
            let due: Vec<Reminder> = db
                .prepare("SELECT id,text,at FROM reminder WHERE fired_at IS NULL AND at<=? ORDER BY at,id")
                .map_err(storage)?
                .query_map([now], row)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            db.execute(
                "UPDATE reminder SET fired_at=?1 WHERE fired_at IS NULL AND at<=?1",
                [now],
            )
            .map_err(storage)?;
            Ok(due
                .into_iter()
                .filter(|r| now - r.at <= LATE_SECS)
                .collect())
        })
        .await
    }

    /// Cancela un pendiente. `NotFound` si no existe o ya sonó.
    pub async fn cancel_reminder(&self, id: u32) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let removed = db
                .execute("DELETE FROM reminder WHERE id=? AND fired_at IS NULL", [id])
                .map_err(storage)?;
            if removed == 0 {
                Err(RepositoryError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }
}

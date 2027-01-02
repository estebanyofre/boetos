//! Persistencia de recordatorios.
use super::*;
use crate::{MAX_REMINDER_CHARS, Reminder};

/// Cuánto tarde puede sonar uno que venció con la app cerrada, en segundos.
const LATE_SECS: u64 = 24 * 3600;
/// Pendientes como máximo: es lo que viaja a un teléfono.
const MAX_PENDING: u32 = 100;
/// Perdidos que se listan como máximo, los más recientes.
const MAX_LOST_LISTED: u32 = 100;
const PENDING: &str = "fired_at IS NULL AND lost_at IS NULL";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: r.get(0)?,
        text: r.get(1)?,
        at: r.get(2)?,
        lost: r.get(3)?,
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
                    &format!("SELECT count(*) FROM reminder WHERE {PENDING}"),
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
            Ok(Reminder {
                id,
                text,
                at,
                lost: false,
            })
        })
        .await
    }

    /// Los que todavía no sonaron, el más próximo primero.
    pub async fn pending_reminders(&self) -> Result<Vec<Reminder>, RepositoryError> {
        self.read(|db| {
            list(
                db,
                &format!("SELECT id,text,at,0 FROM reminder WHERE {PENDING} ORDER BY at,id"),
            )
        })
        .await
    }

    /// Lo que la persona puede ver y quitar: los perdidos (los más recientes) y los pendientes,
    /// ordenados por su hora.
    pub async fn open_reminders(&self) -> Result<Vec<Reminder>, RepositoryError> {
        self.read(|db| {
            list(
                db,
                &format!(
                    "SELECT * FROM (SELECT id,text,at,1 FROM reminder WHERE lost_at IS NOT NULL
                        ORDER BY at DESC LIMIT {MAX_LOST_LISTED})
                     UNION ALL SELECT id,text,at,0 FROM reminder WHERE {PENDING}
                     ORDER BY 3,1"
                ),
            )
        })
        .await
    }

    /// Reserva el próximo vencido a `now` (segundos Unix) para mostrarlo y dice cuántos pasaron a
    /// perdidos: los de más de un día de atraso y los que quedaron reservados sin confirmar (la
    /// app se cerró mientras avisaba). Se atiende de a uno: hay que cerrar cada reserva con
    /// [`finish_reminder`](Self::finish_reminder) antes de pedir la siguiente.
    pub async fn claim_due_reminder(
        &self,
        now: u64,
    ) -> Result<(Option<Reminder>, usize), RepositoryError> {
        self.write(move |db| {
            let lost = db
                .execute(
                    &format!(
                        "UPDATE reminder SET lost_at=?1
                         WHERE {PENDING} AND (claimed_at IS NOT NULL OR at<?2)"
                    ),
                    params![now, now.saturating_sub(LATE_SECS)],
                )
                .map_err(storage)?;
            let due = db
                .query_row(
                    &format!(
                        "SELECT id,text,at,0 FROM reminder WHERE {PENDING} AND at<=?
                         ORDER BY at,id LIMIT 1"
                    ),
                    [now],
                    row,
                )
                .optional()
                .map_err(storage)?;
            if let Some(due) = &due {
                db.execute(
                    "UPDATE reminder SET claimed_at=? WHERE id=?",
                    params![now, due.id],
                )
                .map_err(storage)?;
            }
            Ok((due, lost))
        })
        .await
    }

    /// Cierra una reserva: con `shown` queda avisado; si el aviso no se pudo mostrar, perdido.
    pub async fn finish_reminder(
        &self,
        id: u32,
        shown: bool,
        now: u64,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let column = if shown { "fired_at" } else { "lost_at" };
            db.execute(
                &format!("UPDATE reminder SET {column}=? WHERE id=? AND {PENDING}"),
                params![now, id],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Cancela un pendiente o descarta un perdido. `NotFound` si no existe o ya se avisó.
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

fn list(db: &Connection, sql: &str) -> Result<Vec<Reminder>, RepositoryError> {
    db.prepare(sql)
        .map_err(storage)?
        .query_map([], row)
        .map_err(storage)?
        .collect::<rusqlite::Result<_>>()
        .map_err(storage)
}

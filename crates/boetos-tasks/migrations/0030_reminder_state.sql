-- Distingue avisado (`fired_at`), perdido (`lost_at`) y pendiente (ninguno). `claimed_at` queda
-- anotado antes de mostrar el aviso: si la app se cierra en el medio, no suena otra vez.
ALTER TABLE reminder ADD COLUMN claimed_at INTEGER;
ALTER TABLE reminder ADD COLUMN lost_at INTEGER;
DROP INDEX reminder_pending;
CREATE INDEX reminder_pending ON reminder(at) WHERE fired_at IS NULL AND lost_at IS NULL;

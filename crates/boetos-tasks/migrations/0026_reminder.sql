-- Recordatorios de una sola vez: suenan en la PC y en los teléfonos que los copiaron (ADR-0022).
CREATE TABLE reminder (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    text TEXT NOT NULL,
    at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    fired_at INTEGER
);
CREATE INDEX reminder_pending ON reminder(at) WHERE fired_at IS NULL;

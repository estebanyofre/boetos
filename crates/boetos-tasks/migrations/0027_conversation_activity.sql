-- Orden por actividad para las páginas del teléfono. Los mensajes anteriores no tienen fecha:
-- su rowid conserva el orden relativo de las inserciones existentes.
ALTER TABLE conversation ADD COLUMN last_activity INTEGER NOT NULL DEFAULT 0;

UPDATE conversation
SET last_activity = COALESCE(
    (SELECT MAX(message.rowid) FROM message WHERE message.conversation_id = conversation.id),
    0
);

CREATE INDEX conversation_activity_idx ON conversation(last_activity DESC, created_at DESC, id DESC);

-- Un chat recién creado, todavía sin mensajes, también es actividad.
CREATE TRIGGER conversation_activity_on_create
AFTER INSERT ON conversation
BEGIN
    UPDATE conversation
    SET last_activity = (SELECT COALESCE(MAX(last_activity), 0) + 1 FROM conversation)
    WHERE id = NEW.id;
END;

CREATE TRIGGER conversation_activity_on_message
AFTER INSERT ON message
BEGIN
    UPDATE conversation
    SET last_activity = (SELECT COALESCE(MAX(last_activity), 0) + 1 FROM conversation)
    WHERE id = NEW.conversation_id;
END;

-- QUAL-05: total attempt duration next to the columns that 0001 already reserved.
ALTER TABLE attempt ADD COLUMN duration_ms INTEGER;

-- Stable discriminant that lets a retry carry a fresh, ephemeral payload.
ALTER TABLE task ADD COLUMN retry_key TEXT;

-- Opaque, host-defined settings; one JSON value per key.
CREATE TABLE preference (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL
);

-- DATA-01: ordered messages. Deleting a conversation removes them with it.
CREATE TABLE message (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal > 0),
    role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'system')),
    content TEXT NOT NULL,
    UNIQUE(conversation_id, ordinal)
);

ALTER TABLE conversation ADD COLUMN memory_excluded INTEGER NOT NULL DEFAULT 0
    CHECK (memory_excluded IN (0, 1));

CREATE TABLE chat_summary (
    conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    through_ordinal INTEGER NOT NULL,
    content TEXT NOT NULL
);

CREATE TABLE chat_embedding (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES message(id) ON DELETE CASCADE,
    vector BLOB NOT NULL CHECK (length(vector) = 1024)
);

CREATE TRIGGER chat_embedding_exclude AFTER UPDATE OF memory_excluded ON conversation
WHEN new.memory_excluded = 1 BEGIN
    DELETE FROM chat_embedding WHERE message_id IN (
        SELECT id FROM message WHERE conversation_id = new.id
    );
END;

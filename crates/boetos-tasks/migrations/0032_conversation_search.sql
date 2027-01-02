-- Dates of old messages are unknown. New messages record their creation time in UTC.
ALTER TABLE message ADD COLUMN created_at TEXT;

-- Stable integer keys for FTS; VACUUM may renumber the implicit rowids of chat and message.
CREATE TABLE conversation_search_key (rowid INTEGER PRIMARY KEY, conversation_id TEXT NOT NULL UNIQUE);
CREATE TABLE message_search_key (rowid INTEGER PRIMARY KEY, message_id TEXT NOT NULL UNIQUE);
CREATE VIEW searchable_conversation AS
    SELECT k.rowid, c.title FROM conversation_search_key k JOIN conversation c ON c.id = k.conversation_id;
CREATE VIEW searchable_message AS
    SELECT k.rowid, m.content FROM message_search_key k JOIN message m ON m.id = k.message_id;

-- Separate external-content indexes: renaming a chat does not touch its messages.
CREATE VIRTUAL TABLE conversation_fts USING fts5(
    title, content='searchable_conversation', tokenize='unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE message_fts USING fts5(
    content, content='searchable_message', tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER conversation_fts_insert AFTER INSERT ON conversation BEGIN
    INSERT INTO conversation_search_key(conversation_id) VALUES (new.id);
    INSERT INTO conversation_fts(rowid, title)
        SELECT rowid, new.title FROM conversation_search_key WHERE conversation_id = new.id;
END;
CREATE TRIGGER conversation_fts_delete AFTER DELETE ON conversation BEGIN
    INSERT INTO conversation_fts(conversation_fts, rowid, title)
        SELECT 'delete', rowid, old.title FROM conversation_search_key WHERE conversation_id = old.id;
    DELETE FROM conversation_search_key WHERE conversation_id = old.id;
END;
CREATE TRIGGER conversation_fts_update AFTER UPDATE OF title ON conversation
WHEN new.title != old.title BEGIN
    INSERT INTO conversation_fts(conversation_fts, rowid, title)
        SELECT 'delete', rowid, old.title FROM conversation_search_key WHERE conversation_id = old.id;
    INSERT INTO conversation_fts(rowid, title)
        SELECT rowid, new.title FROM conversation_search_key WHERE conversation_id = new.id;
END;

CREATE TRIGGER message_fts_insert AFTER INSERT ON message WHEN new.role != 'system' BEGIN
    INSERT INTO message_search_key(message_id) VALUES (new.id);
    INSERT INTO message_fts(rowid, content)
        SELECT rowid, new.content FROM message_search_key WHERE message_id = new.id;
END;
CREATE TRIGGER message_fts_delete AFTER DELETE ON message WHEN old.role != 'system' BEGIN
    INSERT INTO message_fts(message_fts, rowid, content)
        SELECT 'delete', rowid, old.content FROM message_search_key WHERE message_id = old.id;
    DELETE FROM message_search_key WHERE message_id = old.id;
END;

-- Messages are append-only; all writers (including task results) use this same index.
INSERT INTO conversation_search_key(conversation_id) SELECT id FROM conversation;
INSERT INTO message_search_key(message_id) SELECT id FROM message WHERE role != 'system';
INSERT INTO conversation_fts(conversation_fts) VALUES ('rebuild');
INSERT INTO message_fts(message_fts) VALUES ('rebuild');

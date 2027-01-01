CREATE TABLE chat_goal (
    conversation_id TEXT PRIMARY KEY NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    data TEXT NOT NULL
);

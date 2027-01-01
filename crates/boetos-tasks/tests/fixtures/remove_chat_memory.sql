DROP TABLE chat_goal;
DROP TRIGGER chat_embedding_exclude;
DROP TABLE chat_embedding;
DROP TABLE chat_summary;
ALTER TABLE conversation DROP COLUMN memory_excluded;
PRAGMA user_version=33;

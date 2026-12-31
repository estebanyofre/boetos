DROP TABLE chat_answer_effect;
DROP INDEX chat_answer_versions;
DROP INDEX chat_last_user;
ALTER TABLE message DROP COLUMN error_code;
ALTER TABLE message DROP COLUMN reply_to;
ALTER TABLE message DROP COLUMN status;
PRAGMA user_version=32;

ALTER TABLE message ADD COLUMN status TEXT NOT NULL DEFAULT 'complete'
    CHECK (status IN ('complete', 'stopped', 'failed') AND (status = 'complete' OR role = 'assistant'));
ALTER TABLE message ADD COLUMN reply_to TEXT REFERENCES message(id)
    CHECK (reply_to IS NULL OR role = 'assistant');
ALTER TABLE message ADD COLUMN error_code TEXT;

CREATE INDEX chat_last_user ON message(conversation_id, ordinal DESC) WHERE role = 'user';
CREATE INDEX chat_answer_versions ON message(reply_to, ordinal DESC) WHERE reply_to IS NOT NULL;

-- Only link historical replies we can identify as model answers. Task or agent
-- notices had the same role, but did not record model usage against the message.
UPDATE message AS answer
SET reply_to = (
    SELECT question.id FROM message AS question
    WHERE question.conversation_id = answer.conversation_id
      AND question.role = 'user' AND question.ordinal < answer.ordinal
    ORDER BY question.ordinal DESC LIMIT 1
)
WHERE answer.role = 'assistant' AND answer.id IN (SELECT message_id FROM message_usage);

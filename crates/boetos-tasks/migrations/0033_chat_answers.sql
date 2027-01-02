ALTER TABLE message ADD COLUMN status TEXT NOT NULL DEFAULT 'complete'
    CHECK (status IN ('complete', 'stopped', 'failed') AND (status = 'complete' OR role = 'assistant'));
ALTER TABLE message ADD COLUMN reply_to TEXT REFERENCES message(id)
    CHECK (reply_to IS NULL OR role = 'assistant');
ALTER TABLE message ADD COLUMN error_code TEXT;

CREATE INDEX chat_last_user ON message(conversation_id, ordinal DESC) WHERE role = 'user';
CREATE INDEX chat_answer_versions ON message(reply_to, ordinal DESC) WHERE reply_to IS NOT NULL;

-- A possible effect is durable before dispatch. Cards alone are pending, not effects.
CREATE TABLE chat_answer_effect (
    id TEXT PRIMARY KEY NOT NULL,
    question_id TEXT NOT NULL REFERENCES message(id) ON DELETE CASCADE,
    attempt_id TEXT NOT NULL,
    action TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'possible', 'complete'))
);
CREATE INDEX chat_answer_effect_by_question ON chat_answer_effect(question_id);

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

-- Historical attempts did not record effects, including when they left no answer.
-- An old question cannot be certified safe to repeat with actions.
INSERT INTO chat_answer_effect (id, question_id, attempt_id, action, state)
    SELECT id, id, id, 'historical_reply', 'possible' FROM message WHERE role = 'user';

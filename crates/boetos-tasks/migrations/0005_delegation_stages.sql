-- Delegation stages (`planning`, `delegating`, `consolidating`) join the values
-- allowed for attempt.stage. SQLite cannot edit a CHECK constraint in place, so
-- the table is rebuilt following https://sqlite.org/lang_altertable.html: the
-- migration runner keeps foreign keys disabled for the whole batch, so the
-- implicit DELETE of DROP TABLE cannot cascade into task_event or task_result,
-- every row is copied verbatim before the swap, and PRAGMA foreign_key_check
-- verifies the result before committing.

CREATE TABLE attempt_new (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    attempt_no INTEGER NOT NULL CHECK(attempt_no > 0),
    state TEXT NOT NULL CHECK(state IN (
        'queued', 'running', 'cancelling', 'completed', 'failed', 'cancelled', 'interrupted'
    )),
    stage TEXT CHECK(stage IS NULL OR (state = 'running' AND stage IN (
        'preparing_input', 'sending', 'streaming', 'verifying', 'repairing',
        'planning', 'delegating', 'consolidating'
    ))),
    error_code TEXT CHECK((state = 'failed') = (error_code IS NOT NULL)),
    provider_id TEXT,
    model TEXT,
    prompt_version TEXT,
    params_json TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    first_token_ms INTEGER,
    duration_ms INTEGER,
    created_at TEXT NOT NULL,
    ended_at TEXT CHECK(
        (state IN ('completed', 'failed', 'cancelled', 'interrupted')) = (ended_at IS NOT NULL)
    ),
    UNIQUE(task_id, attempt_no)
);
INSERT INTO attempt_new (
    id, task_id, attempt_no, state, stage, error_code, provider_id, model,
    prompt_version, params_json, input_tokens, output_tokens, first_token_ms,
    duration_ms, created_at, ended_at
)
SELECT
    id, task_id, attempt_no, state, stage, error_code, provider_id, model,
    prompt_version, params_json, input_tokens, output_tokens, first_token_ms,
    duration_ms, created_at, ended_at
FROM attempt;
DROP TABLE attempt;
ALTER TABLE attempt_new RENAME TO attempt;
CREATE UNIQUE INDEX one_live_attempt_per_task ON attempt(task_id)
    WHERE state IN ('queued', 'running', 'cancelling');

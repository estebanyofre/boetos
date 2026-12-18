CREATE TABLE conversation (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE task (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT REFERENCES conversation(id) ON DELETE SET NULL,
    request_id TEXT UNIQUE NOT NULL,
    objective TEXT NOT NULL,
    request_fingerprint TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX task_by_conversation ON task(conversation_id);

CREATE TABLE attempt (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    attempt_no INTEGER NOT NULL CHECK(attempt_no > 0),
    state TEXT NOT NULL CHECK(state IN (
        'queued', 'running', 'cancelling', 'completed', 'failed', 'cancelled', 'interrupted'
    )),
    stage TEXT CHECK(stage IS NULL OR (state = 'running' AND stage IN (
        'preparing_input', 'sending', 'streaming', 'verifying', 'repairing'
    ))),
    error_code TEXT CHECK((state = 'failed') = (error_code IS NOT NULL)),
    provider_id TEXT,
    model TEXT,
    prompt_version TEXT,
    params_json TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    first_token_ms INTEGER,
    created_at TEXT NOT NULL,
    ended_at TEXT CHECK(
        (state IN ('completed', 'failed', 'cancelled', 'interrupted')) = (ended_at IS NOT NULL)
    ),
    UNIQUE(task_id, attempt_no)
);
CREATE UNIQUE INDEX one_live_attempt_per_task ON attempt(task_id)
    WHERE state IN ('queued', 'running', 'cancelling');

CREATE TABLE task_event (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    attempt_id TEXT NOT NULL REFERENCES attempt(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL CHECK(event_type IN ('state_changed', 'stage_changed', 'task_deleted')),
    schema_version INTEGER NOT NULL,
    state TEXT NOT NULL,
    stage TEXT,
    message_key TEXT NOT NULL,
    message_args_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX event_by_attempt ON task_event(attempt_id);

CREATE TABLE task_result (
    attempt_id TEXT PRIMARY KEY NOT NULL REFERENCES attempt(id) ON DELETE CASCADE,
    output_schema_version INTEGER NOT NULL,
    summary TEXT NOT NULL,
    result_json TEXT NOT NULL,
    references_json TEXT NOT NULL,
    validation_json TEXT NOT NULL,
    omissions_json TEXT NOT NULL
);

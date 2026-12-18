-- QUAL-06: the user rates a result. At most one rating per attempt; saving again replaces it.
-- Deleting a task removes its ratings with it (cascade), in the same transaction.
CREATE TABLE feedback (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    attempt_id TEXT NOT NULL UNIQUE REFERENCES attempt(id) ON DELETE CASCADE,
    rating TEXT NOT NULL CHECK(rating IN ('up', 'down')),
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK(updated_at >= created_at)
);
CREATE INDEX feedback_by_task ON feedback(task_id);

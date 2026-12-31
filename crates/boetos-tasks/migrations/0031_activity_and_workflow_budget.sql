CREATE INDEX task_by_creation ON task(created_at DESC, id DESC);

-- A charge is durable before the request can reach the provider. Without
-- confirmed usage the full amount remains charged, including after a crash.
CREATE TABLE workflow_llm_charge (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL REFERENCES workflow_run(id) ON DELETE CASCADE,
    workflow_id TEXT NOT NULL,
    admitted_at INTEGER NOT NULL,
    tokens INTEGER NOT NULL CHECK (tokens >= 0),
    settled INTEGER NOT NULL DEFAULT 0 CHECK (settled IN (0, 1))
) STRICT;
CREATE INDEX workflow_llm_charge_by_run ON workflow_llm_charge(run_id);
CREATE INDEX workflow_llm_charge_by_day ON workflow_llm_charge(workflow_id, admitted_at);

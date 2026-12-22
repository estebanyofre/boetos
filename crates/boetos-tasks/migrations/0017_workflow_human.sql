-- Pausas para la persona (TK #66): estados `waiting_for_human` y `waiting`.
-- Los CHECK no se pueden alterar, así que se reconstruyen las dos tablas. Los
-- pasos viejos se borran antes que sus runs para que nada caiga en cascada.
CREATE TABLE workflow_run_new (
  id TEXT PRIMARY KEY,
  workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  hash TEXT NOT NULL,
  trigger_kind TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('queued','running','completed','failed','cancelled','interrupted','ignored','waiting_for_human')),
  dry_run INTEGER NOT NULL DEFAULT 0 CHECK (dry_run IN (0,1)),
  inputs TEXT NOT NULL,
  trigger TEXT NOT NULL,
  output TEXT NOT NULL,
  error TEXT,
  started_at INTEGER NOT NULL,
  ended_at INTEGER,
  duration_ms INTEGER NOT NULL DEFAULT 0,
  tokens INTEGER NOT NULL DEFAULT 0,
  resumed_from TEXT
) STRICT;

CREATE TABLE workflow_step_new (
  run_id TEXT NOT NULL REFERENCES workflow_run_new(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  path TEXT NOT NULL,
  node_id TEXT NOT NULL,
  node_type TEXT NOT NULL,
  attempt INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('running','completed','failed','skipped','simulated','reused','cancelled','waiting')),
  input TEXT NOT NULL,
  output TEXT NOT NULL,
  error TEXT,
  ports TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  duration_ms INTEGER NOT NULL DEFAULT 0,
  tokens INTEGER NOT NULL DEFAULT 0,
  untrusted INTEGER NOT NULL DEFAULT 0 CHECK (untrusted IN (0,1)),
  note TEXT,
  idempotency_key TEXT NOT NULL,
  PRIMARY KEY (run_id, seq),
  UNIQUE (run_id, path, attempt)
) STRICT;

INSERT INTO workflow_run_new SELECT * FROM workflow_run;
INSERT INTO workflow_step_new SELECT * FROM workflow_step;
DROP TABLE workflow_step;
DROP TABLE workflow_run;
ALTER TABLE workflow_run_new RENAME TO workflow_run;
ALTER TABLE workflow_step_new RENAME TO workflow_step;
CREATE INDEX workflow_run_by_workflow ON workflow_run(workflow_id, started_at DESC);
CREATE INDEX workflow_run_live ON workflow_run(state) WHERE state IN ('queued','running','waiting_for_human');

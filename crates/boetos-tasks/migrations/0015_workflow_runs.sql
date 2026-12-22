-- Workflows: ejecuciones, pasos y estado persistente (ADR-0008, TK #54).
-- Los payloads (entradas, salidas, parametros) son JSON ya recortado por el
-- motor; nunca llevan secretos (el motor no los recibe).
CREATE TABLE workflow_run (
  id TEXT PRIMARY KEY,
  workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
  version INTEGER NOT NULL,
  hash TEXT NOT NULL,
  trigger_kind TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('queued','running','completed','failed','cancelled','interrupted','ignored')),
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

CREATE INDEX workflow_run_by_workflow ON workflow_run(workflow_id, started_at DESC);
CREATE INDEX workflow_run_live ON workflow_run(state) WHERE state IN ('queued','running');

CREATE TABLE workflow_step (
  run_id TEXT NOT NULL REFERENCES workflow_run(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  path TEXT NOT NULL,
  node_id TEXT NOT NULL,
  node_type TEXT NOT NULL,
  attempt INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('running','completed','failed','skipped','simulated','reused','cancelled')),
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

CREATE TABLE workflow_state (
  workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  value TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (workflow_id, key)
) STRICT;

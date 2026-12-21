-- Workflows (ADR-0008). Un workflow tiene versiones inmutables y un estado; la
-- definición vive como JSON en `workflow_version` y se valida en el dominio
-- (`boetos-workflows`), no en la base.
CREATE TABLE workflow (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft','approved','active','paused')),
    origin TEXT NOT NULL CHECK (origin IN ('user','agent')),
    current_version INTEGER NOT NULL CHECK (current_version >= 1),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE workflow_version (
    workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version >= 1),
    definition TEXT NOT NULL,
    hash TEXT NOT NULL,
    author TEXT NOT NULL CHECK (author IN ('user','agent')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (workflow_id, version)
);

-- Los disparadores activos se consultan por estado.
CREATE INDEX workflow_status ON workflow(status);

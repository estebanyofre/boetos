-- Proyectos (una carpeta de trabajo cada uno) y trabajos de terminal: una
-- herramienta externa (Codex, Claude Code u OpenCode) lanzada dentro de la
-- carpeta de un proyecto. Lo que propone un agente queda pendiente hasta que
-- la persona lo aprueba; la salida se conserva (solo la cola) para supervisarla.
CREATE TABLE project (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    path TEXT NOT NULL CHECK(trim(path) <> ''),
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX project_name_unique ON project(lower(name));
CREATE UNIQUE INDEX project_path_unique ON project(path);

CREATE TABLE cli_job (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project(id) ON DELETE CASCADE,
    tool TEXT NOT NULL CHECK(tool IN('codex','claude','opencode')),
    prompt TEXT NOT NULL CHECK(trim(prompt) <> ''),
    state TEXT NOT NULL CHECK(state IN('pending','queued','running','completed','failed','cancelled')),
    origin TEXT NOT NULL CHECK(origin IN('user','agent')),
    exit_code INTEGER,
    output TEXT NOT NULL DEFAULT '',
    stalled INTEGER NOT NULL DEFAULT 0 CHECK(stalled IN(0,1)),
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    last_output_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX cli_job_by_state ON cli_job(state, created_at);

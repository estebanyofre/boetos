-- Orquestaci�n: un agente principal configurable, subagentes, sus ejecuciones
-- observables, disparadores (schedules y hooks) y skills que los propios
-- agentes pueden proponer. Lo creado por un agente queda sin aprobar hasta que
-- la persona lo apruebe; nada sin aprobar se inyecta ni se dispara.
ALTER TABLE skill ADD COLUMN origin TEXT NOT NULL DEFAULT 'user' CHECK(origin IN('user','agent'));
ALTER TABLE skill ADD COLUMN approved INTEGER NOT NULL DEFAULT 1 CHECK(approved IN(0,1));

CREATE TABLE agent (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    role TEXT NOT NULL CHECK(role IN('main','sub')),
    system_prompt TEXT NOT NULL,
    model TEXT NOT NULL DEFAULT '',
    max_steps INTEGER NOT NULL DEFAULT 6 CHECK(max_steps BETWEEN 1 AND 20),
    can_delegate INTEGER NOT NULL DEFAULT 0 CHECK(can_delegate IN(0,1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX agent_single_main ON agent(role) WHERE role='main';
CREATE UNIQUE INDEX agent_name_unique ON agent(lower(name));

CREATE TABLE agent_run (
    id TEXT PRIMARY KEY NOT NULL,
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    parent_run_id TEXT REFERENCES agent_run(id) ON DELETE SET NULL,
    source TEXT NOT NULL CHECK(source IN('chat','schedule','hook','delegate')),
    goal TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN('queued','running','completed','failed','cancelled')),
    result TEXT,
    error TEXT,
    steps INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX agent_run_by_state ON agent_run(state, created_at);

CREATE TABLE agent_run_step (
    run_id TEXT NOT NULL REFERENCES agent_run(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN('model','action','result','note')),
    text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY(run_id, ordinal)
);

CREATE TABLE agent_trigger (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN('schedule','hook')),
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL CHECK(trim(prompt) <> ''),
    interval_secs INTEGER CHECK(interval_secs IS NULL OR interval_secs >= 60),
    event TEXT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN(0,1)),
    approved INTEGER NOT NULL DEFAULT 1 CHECK(approved IN(0,1)),
    origin TEXT NOT NULL DEFAULT 'user' CHECK(origin IN('user','agent')),
    next_run_at INTEGER,
    last_run_at INTEGER,
    created_at INTEGER NOT NULL,
    CHECK((kind='schedule' AND interval_secs IS NOT NULL AND event IS NULL)
       OR (kind='hook' AND event IS NOT NULL AND interval_secs IS NULL))
);

-- Consumo de cada ejecución y de cada respuesta del chat, topes por ejecución e índices
-- para listar ejecuciones y purgar el historial. Lo anterior queda sin consumo conocido.
ALTER TABLE agent_run ADD COLUMN provider TEXT;
ALTER TABLE agent_run ADD COLUMN model TEXT;
ALTER TABLE agent_run ADD COLUMN input_tokens INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_run ADD COLUMN output_tokens INTEGER NOT NULL DEFAULT 0;
-- 1 si el proveedor no informó el uso de alguna llamada y se calculó por el texto.
ALTER TABLE agent_run ADD COLUMN tokens_estimated INTEGER NOT NULL DEFAULT 0
    CHECK(tokens_estimated IN (0,1));

CREATE TABLE message_usage (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES message(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    tokens_estimated INTEGER NOT NULL CHECK(tokens_estimated IN (0,1))
);

-- Topes de cada ejecución y de cada respuesta del chat: 30 minutos y un millón de tokens.
CREATE TABLE run_limit (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    max_secs INTEGER NOT NULL CHECK(max_secs > 0),
    max_tokens INTEGER NOT NULL CHECK(max_tokens > 0)
);
INSERT INTO run_limit VALUES (1, 1800, 1000000);

CREATE INDEX agent_run_recent ON agent_run(created_at DESC);
-- Borrar una ejecución busca a las que delegó (ON DELETE SET NULL).
CREATE INDEX agent_run_parent ON agent_run(parent_run_id);
CREATE INDEX tool_call_started ON tool_call(started_at);
CREATE INDEX workflow_run_started ON workflow_run(started_at);

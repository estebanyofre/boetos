-- Nivel de aprobación por chat, automatización y ejecución, y permisos «siempre» de
-- acciones propias. Lo que ya existía queda en semiautomático.
ALTER TABLE conversation ADD COLUMN approval TEXT NOT NULL DEFAULT 'semi_automatic'
    CHECK(approval IN ('manual','semi_automatic','automatic'));
ALTER TABLE agent_trigger ADD COLUMN approval TEXT NOT NULL DEFAULT 'semi_automatic'
    CHECK(approval IN ('manual','semi_automatic','automatic'));

-- Una ejecución sigue el nivel vigente de su chat; `approval` rige si no tiene uno.
ALTER TABLE agent_run ADD COLUMN approval TEXT NOT NULL DEFAULT 'semi_automatic'
    CHECK(approval IN ('manual','semi_automatic','automatic'));
ALTER TABLE agent_run ADD COLUMN conversation_id TEXT REFERENCES conversation(id) ON DELETE SET NULL;
CREATE INDEX agent_run_conversation ON agent_run(conversation_id);

-- Nivel de los chats nuevos.
CREATE TABLE approval_default (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    level TEXT NOT NULL CHECK(level IN ('manual','semi_automatic','automatic'))
);
INSERT INTO approval_default VALUES (1, 'semi_automatic');

-- `key` nombra la acción y, si hace falta, a qué se aplica (`run_workflow:resumen@3`).
CREATE TABLE action_grant (
    key TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    granted_at INTEGER NOT NULL
);

-- Herramientas MCP que un workflow activado en Automático puede usar. No es un «siempre»
-- del agente: vale solo para ese workflow y mientras el servidor no cambie la herramienta.
CREATE TABLE workflow_tool_grant (
    workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL REFERENCES mcp_server(item_id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    descriptor TEXT NOT NULL,
    PRIMARY KEY(workflow_id, item_id, tool)
);
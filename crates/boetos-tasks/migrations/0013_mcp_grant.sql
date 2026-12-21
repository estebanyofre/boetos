-- Permiso «siempre» del agente para una herramienta MCP. Guarda el descriptor visto al
-- concederlo: si el servidor lo cambia, el permiso deja de valer. Se va con el servidor.
CREATE TABLE mcp_grant (
    item_id TEXT NOT NULL REFERENCES mcp_server(item_id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    descriptor TEXT NOT NULL,
    granted_at INTEGER NOT NULL,
    PRIMARY KEY(item_id, tool)
);

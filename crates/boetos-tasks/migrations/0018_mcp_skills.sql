-- Indicaciones que cada servidor escribió sobre sí mismo (texto externo).
CREATE TABLE mcp_server_info (
    item_id TEXT PRIMARY KEY NOT NULL REFERENCES mcp_server(item_id) ON DELETE CASCADE,
    instructions TEXT NOT NULL
);
-- Skill de un servidor que la persona aprobó, atada a su manifiesto completo: si cambia un
-- archivo, deja de valer. La identidad es (servidor, URI), no el nombre.
CREATE TABLE mcp_skill_grant (
    item_id TEXT NOT NULL REFERENCES mcp_server(item_id) ON DELETE CASCADE,
    uri TEXT NOT NULL,
    manifest TEXT NOT NULL,
    granted_at INTEGER NOT NULL,
    PRIMARY KEY(item_id, uri)
);

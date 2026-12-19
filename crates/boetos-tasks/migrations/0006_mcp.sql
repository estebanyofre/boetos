-- Configuración local sin credenciales. Cada alta recibe una identidad nueva.
CREATE TABLE mcp_server (
    item_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog_item(id) ON DELETE CASCADE,
    registration TEXT UNIQUE NOT NULL,
    definition TEXT NOT NULL
);
CREATE TABLE mcp_tool (
    item_id TEXT NOT NULL REFERENCES mcp_server(item_id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    descriptor TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
    PRIMARY KEY(item_id,name)
);
-- Sin referencias en cascada: la auditoría debe sobrevivir a la baja.
CREATE TABLE tool_call (
    id TEXT PRIMARY KEY NOT NULL,
    profile_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    version TEXT NOT NULL,
    tool TEXT NOT NULL,
    approved INTEGER NOT NULL DEFAULT 0 CHECK(approved IN (0,1)),
    state TEXT NOT NULL CHECK(state IN ('denied','pending','declined','running',
        'revoked','cancelled','failed','tool_error','succeeded','interrupted')),
    started_at INTEGER NOT NULL,
    finished_at INTEGER
);
CREATE INDEX active_calls ON tool_call(item_id,profile_id) WHERE state IN ('pending','running');
-- La revocación sobrevive incluso a una reasignación inmediata entre dos lecturas.
CREATE TRIGGER revoke_mcp_assignment AFTER DELETE ON catalog_assignment BEGIN
    UPDATE tool_call SET state='revoked',finished_at=unixepoch()
    WHERE item_id=OLD.item_id AND profile_id=OLD.profile_id AND state IN ('pending','running');
END;
CREATE TRIGGER revoke_mcp_profile AFTER UPDATE ON profile BEGIN
    UPDATE tool_call SET state='revoked',finished_at=unixepoch()
    WHERE profile_id=OLD.id AND state IN ('pending','running');
END;
CREATE TRIGGER disable_mcp_tool AFTER UPDATE OF enabled ON mcp_tool WHEN NEW.enabled=0 BEGIN
    UPDATE tool_call SET state='revoked',finished_at=unixepoch()
    WHERE item_id=OLD.item_id AND tool=OLD.name AND state IN ('pending','running');
END;
CREATE TRIGGER remove_mcp_tool AFTER DELETE ON mcp_tool BEGIN
    UPDATE tool_call SET state='revoked',finished_at=unixepoch()
    WHERE item_id=OLD.item_id AND tool=OLD.name AND state IN ('pending','running');
END;

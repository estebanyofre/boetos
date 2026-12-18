-- Fase 5: perfiles personalizados, catálogo MCP/skills y sus asignaciones.
-- Los perfiles predefinidos se derivan al arrancar y nunca se guardan: aquí solo
-- viven los permanentes y temporales del Coordinador. Los textos de `kind` y
-- `reasoning` son la forma snake_case de los enums del dominio (serde).
CREATE TABLE profile (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    kind TEXT NOT NULL CHECK(kind IN ('permanent', 'temporary')),
    provider_id TEXT NOT NULL,
    model TEXT NOT NULL,
    reasoning TEXT NOT NULL CHECK(reasoning IN ('low', 'medium', 'high')),
    -- Prompt propio y vencimiento (segundos Unix), presentes solo en los temporales.
    prompt TEXT,
    expires_at INTEGER,
    -- Momento de alta; solo da un orden de listado estable, no se expone al dominio.
    created_at TEXT NOT NULL,
    CHECK (
        (kind = 'temporary' AND prompt IS NOT NULL AND trim(prompt) <> '' AND expires_at IS NOT NULL)
        OR (kind = 'permanent' AND prompt IS NULL AND expires_at IS NULL)
    )
);
CREATE INDEX profile_by_created ON profile(created_at, id);

-- Ítems registrables: servidores MCP y skills empaquetadas.
CREATE TABLE catalog_item (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    kind TEXT NOT NULL CHECK(kind IN ('mcp_server', 'skill')),
    version TEXT NOT NULL,
    read_only INTEGER NOT NULL CHECK(read_only IN (0, 1))
);

-- Par (perfil, ítem); revocar borra el par al instante. No referencia
-- profile(id): las asignaciones también alcanzan perfiles predefinidos,
-- que se derivan y nunca se guardan.
CREATE TABLE catalog_assignment (
    profile_id TEXT NOT NULL,
    item_id TEXT NOT NULL REFERENCES catalog_item(id) ON DELETE CASCADE,
    PRIMARY KEY (profile_id, item_id)
);

-- La baja y la poda liberan el id sin transferir permisos a su próximo titular.
CREATE TRIGGER profile_cleanup AFTER DELETE ON profile BEGIN
    DELETE FROM catalog_assignment WHERE profile_id = OLD.id;
END;
CREATE TRIGGER profile_initial_permissions AFTER INSERT ON profile BEGIN
    DELETE FROM catalog_assignment WHERE profile_id = NEW.id;
END;

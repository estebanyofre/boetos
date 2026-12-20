-- Memoria persistente del agente: datos por categoría con vida mínima de 30 días
-- (2592000 s), relaciones entre ellos y la conversación de la que salieron.
-- `expires_at` NULL significa «para siempre»; si existe, nunca es menor que
-- creación + 30 días. La conversación de origen no tiene clave foránea: borrar
-- el chat no borra el recuerdo.
CREATE TABLE memory_item (
    id TEXT PRIMARY KEY NOT NULL,
    category TEXT NOT NULL CHECK(category IN('preference','fact','person','project','decision','procedure','other')),
    title TEXT NOT NULL CHECK(trim(title) <> ''),
    content TEXT NOT NULL CHECK(trim(content) <> ''),
    origin TEXT NOT NULL CHECK(origin IN('user','agent')),
    source_conversation_id TEXT,
    created_at INTEGER NOT NULL,
    expires_at INTEGER CHECK(expires_at IS NULL OR expires_at >= created_at + 2592000)
);
CREATE INDEX memory_item_category ON memory_item(category, created_at DESC);

CREATE TABLE memory_link (
    from_id TEXT NOT NULL REFERENCES memory_item(id) ON DELETE CASCADE,
    to_id TEXT NOT NULL REFERENCES memory_item(id) ON DELETE CASCADE,
    relation TEXT NOT NULL CHECK(trim(relation) <> ''),
    created_at INTEGER NOT NULL,
    PRIMARY KEY(from_id, to_id, relation),
    CHECK(from_id <> to_id)
);
CREATE INDEX memory_link_to ON memory_link(to_id);

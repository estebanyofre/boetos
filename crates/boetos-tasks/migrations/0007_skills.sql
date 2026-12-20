-- Skills de solo instrucciones: texto que se agrega al contexto del perfil al
-- que se asignan. No contienen código ni conceden permisos. La baja del ítem
-- del catálogo elimina la skill y, por cascada, sus asignaciones.
CREATE TABLE skill (
    item_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog_item(id) ON DELETE CASCADE,
    instructions TEXT NOT NULL CHECK(trim(instructions) <> ''),
    updated_at INTEGER NOT NULL
);

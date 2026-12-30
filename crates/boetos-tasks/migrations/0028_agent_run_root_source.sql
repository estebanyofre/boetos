-- La raíz puede purgarse mientras una descendiente sigue viva.
ALTER TABLE agent_run ADD COLUMN root_source TEXT NOT NULL DEFAULT 'chat'
    CHECK(root_source IN ('chat','schedule','hook'));

-- Recupera el origen de las cadenas que todavía existen. Una delegación
-- sin padre disponible se trata como de chat; al arrancar no se reanudan
-- las ejecuciones que quedaron a medias.
WITH RECURSIVE roots(id, root_source) AS (
    SELECT id, CASE source WHEN 'delegate' THEN 'chat' ELSE source END
    FROM agent_run
    WHERE parent_run_id IS NULL
    UNION ALL
    SELECT child.id, roots.root_source
    FROM agent_run child JOIN roots ON child.parent_run_id = roots.id
)
UPDATE agent_run SET root_source = roots.root_source
FROM roots WHERE agent_run.id = roots.id;

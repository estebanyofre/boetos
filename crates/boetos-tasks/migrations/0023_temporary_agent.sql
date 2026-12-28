-- Un agente temporal sirve para una sola ejecución; no se borra, así su historial se conserva.
ALTER TABLE agent ADD COLUMN temporary INTEGER NOT NULL DEFAULT 0 CHECK(temporary IN (0,1));

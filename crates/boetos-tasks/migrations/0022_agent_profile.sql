-- El perfil que ejecuta cada agente ('' = sin perfil) y con cuál corrió cada ejecución.
ALTER TABLE agent ADD COLUMN profile_id TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_run ADD COLUMN profile_id TEXT;
ALTER TABLE agent_run ADD COLUMN reasoning TEXT;

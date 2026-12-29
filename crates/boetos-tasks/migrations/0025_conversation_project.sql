-- Un chat puede pertenecer a un proyecto: el agente trabaja en su carpeta (ADR-0019).
ALTER TABLE conversation ADD COLUMN project_id TEXT REFERENCES project(id) ON DELETE SET NULL;

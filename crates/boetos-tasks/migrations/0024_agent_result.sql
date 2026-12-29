-- Resultado con esquema: qué tarea lo exige, con qué versión y el informe de validación.
ALTER TABLE agent_run ADD COLUMN result_task TEXT;
ALTER TABLE agent_run ADD COLUMN result_schema TEXT;
ALTER TABLE agent_run ADD COLUMN result_report TEXT;

-- Un vencimiento observado por disparador; se confirma al registrar la ejecución.
ALTER TABLE agent_trigger ADD COLUMN pending_at INTEGER;
ALTER TABLE agent_trigger ADD COLUMN pending_until INTEGER;
ALTER TABLE agent_trigger ADD COLUMN pending_reason TEXT;
ALTER TABLE agent_trigger ADD COLUMN last_skip_at INTEGER;
ALTER TABLE agent_trigger ADD COLUMN last_skip_reason TEXT;

ALTER TABLE workflow_trigger_state ADD COLUMN pending_at INTEGER;
ALTER TABLE workflow_trigger_state ADD COLUMN pending_until INTEGER;
ALTER TABLE workflow_trigger_state ADD COLUMN pending_reason TEXT;
ALTER TABLE workflow_trigger_state ADD COLUMN last_skip_at INTEGER;
ALTER TABLE workflow_trigger_state ADD COLUMN last_skip_reason TEXT;

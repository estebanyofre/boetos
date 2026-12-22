-- Workflows: cursores del planificador y su configuración (ADR-0008, TK #55).
-- Un cursor por workflow y disparador; `poll` es el estado de detección de
-- cambio en JSON (valor anterior, ids vistos como huellas, candidato pendiente).
-- Solo guarda lo que midió la sonda: nunca contenido de personas ni secretos.
CREATE TABLE workflow_trigger_state (
  workflow_id TEXT NOT NULL REFERENCES workflow(id) ON DELETE CASCADE,
  trigger_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  next_fire_at INTEGER,
  last_measurement_at INTEGER,
  measurements INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  poll TEXT NOT NULL,
  PRIMARY KEY (workflow_id, trigger_id)
) STRICT;

-- Una sola fila (id = 1): interruptor «pausar todos» y topes. Sin fila = valores
-- predeterminados.
CREATE TABLE workflow_scheduler (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  paused INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0,1)),
  runs_per_hour INTEGER NOT NULL,
  simultaneous INTEGER NOT NULL
) STRICT;

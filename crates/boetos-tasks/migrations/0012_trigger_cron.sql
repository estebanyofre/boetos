-- Los schedules pasan de «cada N segundos» a una expresión cron (5 campos, o 6 con segundos
-- primero), en hora local. Lo que ya existía se convierte a su cron equivalente (aproximado
-- para los intervalos que no son múltiplos de minuto, hora o día). El próximo disparo se
-- recalcula en la app al arrancar si hace falta; se conserva el guardado.
CREATE TABLE agent_trigger_new (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN('schedule','hook')),
    name TEXT NOT NULL CHECK(trim(name) <> ''),
    agent_id TEXT NOT NULL REFERENCES agent(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL CHECK(trim(prompt) <> ''),
    cron TEXT,
    event TEXT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN(0,1)),
    approved INTEGER NOT NULL DEFAULT 1 CHECK(approved IN(0,1)),
    origin TEXT NOT NULL DEFAULT 'user' CHECK(origin IN('user','agent')),
    next_run_at INTEGER,
    last_run_at INTEGER,
    created_at INTEGER NOT NULL,
    CHECK((kind='schedule' AND cron IS NOT NULL AND event IS NULL)
       OR (kind='hook' AND event IS NOT NULL AND cron IS NULL))
);

INSERT INTO agent_trigger_new(id,kind,name,agent_id,prompt,cron,event,enabled,approved,origin,next_run_at,last_run_at,created_at)
SELECT id,kind,name,agent_id,prompt,
    CASE WHEN kind='schedule' THEN
        CASE
            WHEN interval_secs < 3600 THEN '*/' || MAX(1, interval_secs / 60) || ' * * * *'
            WHEN interval_secs < 86400 THEN '0 */' || (interval_secs / 3600) || ' * * *'
            WHEN interval_secs < 172800 THEN '0 0 * * *'
            ELSE '0 0 */' || MIN(31, interval_secs / 86400) || ' * *'
        END
    END,
    event,enabled,approved,origin,next_run_at,last_run_at,created_at
FROM agent_trigger;

DROP TABLE agent_trigger;
ALTER TABLE agent_trigger_new RENAME TO agent_trigger;

-- Boetos deja de lanzar herramientas de terminal (TK #93). Se va el historial de esos
-- trabajos; los proyectos registrados se conservan.
DROP TABLE cli_job;

-- Estos eventos ya no ocurren: una automatización que los escuche no se dispararía nunca.
DELETE FROM agent_trigger WHERE event IN ('cli_finished','cli_failed','cli_stalled');

-- Un workflow que los use deja de ser válido. No se borra: queda en pausa y, al abrirlo,
-- la validación explica qué hay que cambiar. Los borradores ya no corren, así que no se tocan.
UPDATE workflow SET status='paused'
WHERE status IN ('active','approved') AND EXISTS (
    SELECT 1
    FROM workflow_version v,
         json_tree(CASE WHEN json_valid(v.definition) THEN v.definition ELSE '{}' END) part
    WHERE v.workflow_id = workflow.id AND v.version = workflow.current_version
      AND CASE WHEN part.type = 'object' THEN
            (json_extract(part.value, '$.type') LIKE 'trigger.hook%'
             OR json_extract(part.value, '$.type') LIKE 'flow.wait\_for\_event%' ESCAPE '\')
            AND json_extract(part.value, '$.params.event') IN ('cli_finished','cli_failed','cli_stalled')
          ELSE 0 END
);

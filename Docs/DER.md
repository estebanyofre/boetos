# DER — persistencia local

Modelo físico inicial para SQLite. El DER describe el MVP; voz, conectores, permisos persistentes y DAG requieren migraciones posteriores. El modo de acceso (escritor único, WAL) está en [ADR-0003](adr/0003-acceso-a-sqlite.md).

La migración 0004 guarda perfiles personalizados (`profile`), servidores MCP y skills (`catalog_item`) y sus asignaciones (`catalog_assignment`, clave compuesta por perfil e ítem). Los predefinidos se derivan en ejecución, por eso solo el ítem tiene clave foránea. Al eliminar, podar o crear un perfil se limpian las asignaciones de ese id en la misma transacción. Antes de autorizar una acción hay que validar la vigencia del perfil además de consultar la asignación.

La migración 0005 permite `planning`, `delegating` y `consolidating` en `attempt.stage`. Reconstruye la tabla conservando las referencias de eventos, resultados y valoraciones. El escritor suspende las claves foráneas en su conexión durante esa migración, comprueba la integridad antes de confirmar y vuelve a activarlas antes de aceptar tareas. Las revisiones divididas guardan el resumen y las referencias por subtarea en `task_result.validation_json`.

La migración 0006 vincula `mcp_server` a `catalog_item` y guarda en `mcp_tool` el descriptor y la habilitación por servidor y nombre. Las asignaciones previas se conservan sin convertir ítems antiguos en ejecutables. `tool_call` guarda identificadores, versión, aprobación, estado y tiempos Unix; sobrevive a la baja del servidor. No guarda argumentos ni respuestas. Al revocar una asignación, editar un perfil o deshabilitar o borrar una herramienta, los disparadores invalidan las llamadas pendientes y en curso en la misma transacción. Al abrir la base, el host de instancia única marca como interrumpidas las llamadas inconclusas sin repetirlas.

```mermaid
erDiagram
    CONVERSATION o|--o{ TASK : context
    CONVERSATION ||--o{ MESSAGE : contains
    TASK ||--|{ ATTEMPT : executes
    ATTEMPT ||--|{ TASK_EVENT : records
    ATTEMPT ||--o| TASK_RESULT : produces
    ATTEMPT ||--o| FEEDBACK : rated_by

    CONVERSATION {
      TEXT id PK
      TEXT title
      TEXT created_at
    }
    MESSAGE {
      TEXT id PK
      TEXT conversation_id FK
      INTEGER ordinal
      TEXT role
      TEXT content
    }
    TASK {
      TEXT id PK
      TEXT conversation_id FK
      TEXT request_id UK
      TEXT objective
      TEXT request_fingerprint
      TEXT retry_key
      TEXT created_at
    }
    ATTEMPT {
      TEXT id PK
      TEXT task_id FK
      INTEGER attempt_no
      TEXT state
      TEXT stage
      TEXT error_code
      TEXT provider_id
      TEXT model
      TEXT prompt_version
      TEXT params_json
      INTEGER input_tokens
      INTEGER output_tokens
      INTEGER first_token_ms
      INTEGER duration_ms
      TEXT created_at
      TEXT ended_at
    }
    TASK_EVENT {
      INTEGER seq PK
      TEXT attempt_id FK
      TEXT event_type
      INTEGER schema_version
      TEXT state
      TEXT stage
      TEXT message_key
      TEXT message_args_json
      TEXT created_at
    }
    TASK_RESULT {
      TEXT attempt_id PK, FK
      INTEGER output_schema_version
      TEXT summary
      TEXT result_json
      TEXT references_json
      TEXT validation_json
      TEXT omissions_json
    }
    FEEDBACK {
      TEXT id PK
      TEXT task_id FK
      TEXT attempt_id UK, FK
      TEXT rating
      TEXT reason
      TEXT created_at
      TEXT updated_at
    }
    PREFERENCE {
      TEXT key PK
      TEXT value_json
    }
```

- IDs opacos; fechas UTC. Activar claves foráneas en cada conexión. `TASK.conversation_id` es nullable.
- `UNIQUE(conversation_id, ordinal)` y `UNIQUE(task_id, attempt_no)`. Índice único parcial por `task_id` para intentos no terminales (`queued`, `running`, `cancelling`). Estado de tarea derivado del intento de mayor número. Limitar el MVP a una ejecución global desde el servicio de tareas.
- `ATTEMPT.stage` es la proyección de la última etapa; solo tiene valor mientras el intento está `running`. `error_code` usa la clasificación de [Arquitectura](ARCHITECTURE.md#errores-clasificados). `prompt_version`, `params_json`, tokens y `first_token_ms` permiten reproducir y comparar respuestas (QUAL-05); `params_json` nunca contiene secretos. `first_token_ms` y `duration_ms` se miden desde el inicio de la ejecución (no incluyen la espera en cola); los metadatos se guardan también cuando el intento falla.
- `TASK.retry_key` es opcional: un discriminante estable que permite reintentar con otro payload efímero si coinciden el objetivo y la clave; sin clave, el reintento exige la misma entrada.
- `MESSAGE.role` es `user`, `assistant` o `system`. `PREFERENCE` guarda un JSON por clave (`language`, `provider`, `shell`); un valor ausente o con forma inválida se lee como el predeterminado.
- `seq` es un cursor global creciente sin reutilización (`INTEGER PRIMARY KEY AUTOINCREMENT`); no usarlo como contador de intentos. Índices para listar tareas por conversación y eventos por intento. Los snapshots leen proyección y cursor en una misma transacción. Si la retención elimina eventos, reconstruir mediante snapshot.
- `TASK_EVENT.event_type` distingue `state_changed` y `stage_changed`. Los mensajes se guardan como clave localizable con argumentos, no como texto en un idioma fijo.
- El resultado se escribe con la transición a `completed` en la misma transacción. Solo una transición terminal es válida por intento. `result_json` guarda la salida validada completa; `references_json` contiene IDs (`F1:H2`) ya resueltos a ruta y rango de líneas; `validation_json` registra comprobaciones, reparación usada y referencias descartadas; `omissions_json` lista archivos o hunks excluidos y el motivo.
- `FEEDBACK` es opcional (QUAL-06) y no copia contenido. Exportar un caso al golden set es una operación aparte, fuera de esta base, con consentimiento explícito.
- Al eliminar una conversación, borrar mensajes en cascada y desvincular tareas por defecto (`SET NULL`). Si el usuario incluye las tareas, eliminar también sus intentos, eventos, resultados y feedback en la misma transacción. Una tarea activa debe quedar detenida antes de su eliminación.
- Guardar el objetivo y referencias mínimas, nunca el diff completo en el historial de tareas por defecto. El reintento de un diff vuelve a pedir selección y revisión del contenido. Las credenciales quedan fuera de SQLite, vinculadas por identificador de proveedor en el almacén del SO.

## Extensión prevista: perfiles y catálogo

```mermaid
erDiagram
    TASK o|--o{ TASK : groups_subtasks
    ATTEMPT ||--o| AGENT_RUN : captures_configuration
    AGENT_PROFILE o|--o{ AGENT_RUN : configures
    MCP_SERVER ||--o{ MCP_TOOL : exposes
    AGENT_PROFILE ||--o{ PROFILE_TOOL : assigns
    MCP_TOOL ||--o{ PROFILE_TOOL : assigned_to
    AGENT_PROFILE ||--o{ PROFILE_SKILL : assigns
    SKILL ||--o{ PROFILE_SKILL : assigned_to
```

`AGENT_PROFILE` guarda el perfil persistente editable y su origen: predefinido, creado por el usuario o creado por el Coordinador. El Coordinador tiene un solo perfil propio. `AGENT_RUN` registra la versión y configuración efectiva usada por el intento, incluida la versión de prompt, con referencia opcional a un perfil persistente: un subagente temporal se registra ahí sin crear una entrada reutilizable. Las tablas de asignaciones representan selección de capacidades, no autorizaciones de ejecución. Versionar herramientas y skills para conservar trazabilidad sin romper el historial cuando se editen o desactiven.

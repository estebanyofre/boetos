# DER — persistencia local

Modelo físico de SQLite. La fuente es `crates/boetos-tasks/migrations/`; `npm run check:docs` falla si acá falta o sobra una tabla o una columna. La configuración de voz y los temas viven en archivos, los conectores todavía no guardan nada y no hay DAG de tareas: una subtarea es una llamada por grupo dentro de un mismo intento. El modo de acceso (escritor único, WAL) está en [ADR-0003](adr/0003-acceso-a-sqlite.md).

La migración 0004 guarda perfiles personalizados (`profile`), servidores MCP y skills (`catalog_item`) y sus asignaciones (`catalog_assignment`, clave compuesta por perfil e ítem). Los predefinidos se derivan en ejecución, por eso solo el ítem tiene clave foránea. Al eliminar, podar o crear un perfil se limpian las asignaciones de ese id en la misma transacción. Antes de autorizar una acción hay que validar la vigencia del perfil además de consultar la asignación.

La migración 0005 permite `planning`, `delegating` y `consolidating` en `attempt.stage`. Reconstruye la tabla conservando las referencias de eventos, resultados y valoraciones. El escritor suspende las claves foráneas en su conexión durante esa migración, comprueba la integridad antes de confirmar y vuelve a activarlas antes de aceptar tareas. Las revisiones divididas guardan el resumen y las referencias por subtarea en `task_result.validation_json`.

La migración 0006 vincula `mcp_server` a `catalog_item` y guarda en `mcp_tool` el descriptor y la habilitación por servidor y nombre. Las asignaciones previas se conservan sin convertir ítems antiguos en ejecutables. `tool_call` guarda identificadores, versión, aprobación, estado y tiempos Unix; sobrevive a la baja del servidor. No guarda argumentos ni respuestas. Al revocar una asignación, editar un perfil o deshabilitar o borrar una herramienta, los disparadores invalidan las llamadas pendientes y en curso en la misma transacción. Al abrir la base, el host de instancia única marca como interrumpidas las llamadas inconclusas sin repetirlas.

La migración 0007 guarda skills de solo instrucciones: un ítem del catálogo de clase `skill` más su texto (`skill`). No contienen código ni conceden permisos. La baja del ítem elimina la skill y, por cascada, sus asignaciones.

La migración 0008 agrega la orquestación. `agent` guarda agentes configurables: hay exactamente uno con rol `main` (índice único parcial) y los nombres no se repiten. `agent_run` registra una ejecución de un agente sobre un objetivo, con su origen (`chat`, `schedule`, `hook`, `delegate`) y una autorreferencia `parent_run_id` para las delegaciones; `agent_run_step` es su registro observable. `agent_trigger` guarda schedules y hooks (ligados a un evento interno); la migración 0012 cambió el intervalo de los schedules por una expresión `cron` en hora local. Disparadores y skills llevan `origin` y `approved`: lo creado por un agente no se dispara ni se inyecta hasta que la persona lo aprueba. Las ejecuciones no se vinculan con tareas ni intentos: la configuración efectiva de un intento queda en `ATTEMPT`.

La migración 0014 agrega los workflows ([ADR-0008](adr/0008-workflows.md)). `workflow` guarda el estado (`draft`, `approved`, `active`, `paused`), el origen (`user` o `agent`) y la versión vigente; `workflow_version` guarda cada versión como JSON, inmutable, con el hash de su contenido (sin `ui`) y quién la escribió. Guardar contenido distinto agrega una versión y vuelve el workflow a `draft`; guardar el mismo contenido solo actualiza las posiciones del lienzo. La definición se valida en el dominio (`boetos-workflows`), no en la base: SQLite solo garantiza los estados permitidos y que no haya versiones huérfanas. Los workflows no se relacionan con `agent_trigger`: conviven.

La migración 0015 agrega `workflow_run` (versión, hash, disparador, estado, tiempos y consumo), `workflow_step` (intento, datos recortados, puertos, duración, error y clave de idempotencia) y `workflow_state` (valores persistentes por clave). Cada intento tiene una única fila por `(run_id, path, attempt)`. Un efecto queda en `running` antes de llamar al host y en un estado terminal al registrar el resultado; si hubo un corte entre ambos, el reintento queda bloqueado hasta que la persona revise qué pasó.

La migración 0017 reconstruye `workflow_run` y `workflow_step` para sumar los estados `waiting_for_human` y `waiting` de las pausas.

La migración 0016 agrega el planificador: `workflow_trigger_state` guarda un cursor por `(workflow_id, trigger_id)` — próxima fecha, versión para la que se calculó, contador y última medición de sondeos, último error de sonda y el estado de detección de cambio en JSON (`poll`: valor anterior, ids vistos como huellas SHA-256 acotadas y candidato pendiente de `for`). Activar un workflow borra sus cursores, para que la primera medición cebe. `workflow_scheduler` guarda una sola fila: el interruptor «pausar todos» y los topes de disparos automáticos por hora y simultáneos. Los cursores no guardan contenido de personas ni secretos: solo lo que la sonda midió.

La migración 0009 guarda proyectos (una carpeta de trabajo cada uno). También creaba `cli_job`, los trabajos de terminal; la migración 0019 (TK #93) la borra con su historial, elimina los disparadores que escuchaban `cli_finished`, `cli_failed` o `cli_stalled` y pone en `paused` los workflows aprobados o activos cuya versión vigente usa esos eventos.

La migración 0010 guarda la memoria del agente. `memory_item` tiene categoría, texto, origen y vencimiento opcional, nunca menor a 30 días desde el alta; `memory_link` son relaciones dirigidas con nombre entre dos memorias distintas. La conversación de origen no tiene clave foránea: borrar el chat no borra el recuerdo. La migración 0011 agrega `conversation.pinned`.

Las migraciones 0013 y 0018 guardan lo que la persona le permitió al agente con servidores MCP. `mcp_grant` es el «siempre» de una herramienta y queda atado al descriptor visto; `mcp_skill_grant`, la aprobación de una skill del servidor, atada a su manifiesto completo. Si el servidor cambia uno u otro, el permiso deja de valer. `mcp_server_info` guarda las indicaciones que el servidor escribió sobre sí mismo (texto externo).

La migración 0020 (TK #94) agrega el nivel de aprobación (`manual`, `semi_automatic` o `automatic`) a `conversation`, `agent_trigger` y `agent_run`, y el chat del que salió cada ejecución. Una ejecución usa el nivel vigente de su chat y, si no tiene, el propio. `approval_default` (una fila) es el de los chats nuevos. `action_grant` guarda los «siempre» de acciones propias, y `workflow_tool_grant`, las herramientas MCP que un workflow activado puede usar: valen solo para él.

La migración 0021 (TK #98) registra el consumo y los topes. `agent_run` suma proveedor, modelo, tokens de entrada y salida, y `tokens_estimated` si el proveedor no informó alguna llamada y se calculó por el texto (cuatro caracteres por token). `message_usage` guarda lo mismo por respuesta del chat y se borra con su mensaje. `run_limit` tiene una sola fila con los topes por ejecución (30 minutos y un millón de tokens de fábrica). La retención sigue en la preferencia `retention` (`{"keep_days": n}`, sin esa clave se conserva todo).

La migración 0022 (TK #147) guarda en `agent` el perfil con el que corre (`profile_id`, vacío sin perfil; no es clave foránea: un perfil borrado deja al agente sin poder correr hasta que la persona elija otro) y en `agent_run` el perfil y el nivel de razonamiento usados. La 0023 marca los agentes temporales (`agent.temporary`): admiten una ejecución, no admiten disparadores y, al terminar, dejan de listarse sin borrarse. La 0024 (TK #148) suma a `agent_run` la tarea que exige resultado con esquema (`result_task`), su versión (`result_schema`) y el informe de validación en JSON (`result_report`). La 0025 (TK #165) agrega `conversation.project_id`, el proyecto en cuya carpeta trabaja el agente en ese chat ([ADR-0019](adr/0019-chats-de-proyecto.md)). La 0027 (TK #194) suma `conversation.last_activity`, que se actualiza al insertar mensajes y ordena la lista del teléfono.

La migración 0028 (TK #197) agrega `agent_run.root_source`, el origen inicial que cada delegación hereda. Se conserva aunque se borre un antepasado de la cadena. Al migrar se recupera el origen de las cadenas aún presentes.

La migración 0029 (TK #196) guarda un vencimiento pendiente y la última omisión en `agent_trigger` y `workflow_trigger_state`. Los cursores anteriores se conservan: al migrar no se inventa un pendiente. Admitir un vencimiento consume el pendiente y registra la ejecución en una transacción.

```mermaid
erDiagram
    CONVERSATION o|--o{ TASK : context
    CONVERSATION ||--o{ MESSAGE : contains
    CONVERSATION ||--|| CONVERSATION_SEARCH_KEY : indexes_title
    MESSAGE ||--o| MESSAGE_SEARCH_KEY : indexes_content
    MESSAGE ||--o| MESSAGE_USAGE : costs
    MESSAGE o|--o{ MESSAGE : answers
    MESSAGE ||--o{ CHAT_ANSWER_EFFECT : tracks
    MESSAGE ||--o| CHAT_EMBEDDING : represents
    CONVERSATION ||--o| CHAT_SUMMARY : summarizes
    CONVERSATION ||--o| CHAT_GOAL : pursues
    TASK ||--|{ ATTEMPT : executes
    ATTEMPT ||--|{ TASK_EVENT : records
    ATTEMPT ||--o| TASK_RESULT : produces
    ATTEMPT ||--o| FEEDBACK : rated_by

    CONVERSATION {
      TEXT id PK
      TEXT title
      INTEGER pinned
      TEXT approval
      TEXT project_id FK
      INTEGER last_activity
      TEXT created_at
      INTEGER memory_excluded
    }
    MESSAGE {
      TEXT id PK
      TEXT conversation_id FK
      INTEGER ordinal
      TEXT role
      TEXT content
      TEXT created_at
      TEXT status
      TEXT reply_to FK
      TEXT error_code
    }
    CHAT_ANSWER_EFFECT {
      TEXT id PK
      TEXT question_id FK
      TEXT attempt_id
      TEXT action
      TEXT state
    }
    CHAT_EMBEDDING {
      TEXT message_id PK, FK
      BLOB vector
    }
    CHAT_GOAL {
      TEXT conversation_id PK, FK
      TEXT data
    }
    CHAT_SUMMARY {
      TEXT conversation_id PK, FK
      INTEGER through_ordinal
      TEXT content
    }
    CONVERSATION_SEARCH_KEY {
      INTEGER rowid PK
      TEXT conversation_id UK
    }
    MESSAGE_SEARCH_KEY {
      INTEGER rowid PK
      TEXT message_id UK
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

- IDs opacos. Tareas, conversación y perfiles guardan sus fechas de alta en RFC 3339 UTC; el vencimiento de los perfiles temporales y todas las marcas de MCP, skills, memoria, orquestación, workflows y proyectos son segundos Unix. Activar claves foráneas en cada conexión. `TASK.conversation_id` es nullable.
- `UNIQUE(conversation_id, ordinal)` y `UNIQUE(task_id, attempt_no)`. Índice único parcial por `task_id` para intentos no terminales (`queued`, `running`, `cancelling`). Estado de tarea derivado del intento de mayor número. Limitar el MVP a una ejecución global desde el servicio de tareas.
- `ATTEMPT.stage` es la proyección de la última etapa; solo tiene valor mientras el intento está `running`. `error_code` usa la clasificación de [Arquitectura](ARCHITECTURE.md#errores-clasificados). `prompt_version`, `params_json`, tokens y `first_token_ms` permiten reproducir y comparar respuestas (QUAL-05); `params_json` nunca contiene secretos. `first_token_ms` y `duration_ms` se miden desde el inicio de la ejecución (no incluyen la espera en cola); los metadatos se guardan también cuando el intento falla.
- `TASK.retry_key` es opcional: un discriminante estable que permite reintentar con otro payload efímero si coinciden el objetivo y la clave; sin clave, el reintento exige la misma entrada. La columna no tiene restricción única en SQLite.
- `MESSAGE.role` es `user`, `assistant` o `system`. `created_at` registra UTC en mensajes nuevos; `NULL` significa que se guardó antes de la migración 0032 y no se conoce su fecha. `PREFERENCE` guarda un JSON por clave (`language`, `provider`, `shell`, `retention`, `chat`); un valor ausente o con forma inválida se lee como el predeterminado.
- La migración 0032 crea dos índices virtuales FTS5 de contenido externo: `conversation_fts(title)` y `message_fts(content)`. Las vistas `searchable_conversation` y `searchable_message` apuntan a los datos originales, con claves enteras explícitas que sobreviven a `VACUUM`. Los disparadores mantienen las claves y el índice al crear o renombrar chats, al agregar mensajes visibles (no `system`) y al borrarlos en cascada. La migración incorpora el historial previo; el comando `rebuild` de FTS5 puede regenerar el índice a partir de esas vistas. La búsqueda local usa `unicode61 remove_diacritics 2`, sin sintaxis de consulta para la persona, busca cada término como comienzo de palabra y devuelve el origen exacto de cada coincidencia. El índice se puede reutilizar sin depender del panel (base del TK #218).
- La migración 0033 agrega `status` (`complete`, `stopped`, `failed`), `reply_to` (id de la pregunta del mismo chat) y `error_code` (solo la clave localizable del fallo). Cada intento nuevo agrega una fila con el mismo `reply_to`; el ordinal ordena las versiones. Los mensajes anteriores quedan completos: se vinculan las respuestas históricas identificables por su registro de consumo, sin confundirlas con avisos de tareas. Dos índices parciales permiten ubicar la última pregunta y sus versiones. La referencia dentro de `message` se elimina junto con el resto del chat al borrarlo.
- `CHAT_ANSWER_EFFECT` se escribe antes de despachar una acción con efectos (`possible`). Si el despacho confirma éxito se marca `complete`; si falla o se interrumpe, se conserva como posible. Las tarjetas sin aplicar quedan `pending` y no cuentan como efecto. `attempt_id` existe aunque el intento no llegue a guardar un mensaje; `question_id` permite consultar todas sus versiones y borrar los efectos en cascada al eliminar el chat. Las preguntas anteriores a la migración quedan con un efecto incierto, porque no se llevaba ese registro.
- La migración 0034 agrega `conversation.memory_excluded`, `chat_summary` (extracto hasta un ordinal) y `chat_embedding` (256 componentes `f32` normalizados en little endian, de un modelo fijado). El índice FTS5 de 0032 se reutiliza, filtrando por la exclusión al recuperar datos para el agente. Excluir borra los vectores en la misma transacción; borrar el chat borra tanto su resumen como sus vectores por cascada y las entradas FTS por los disparadores existentes. [ADR-0030](adr/0030-memoria-local-de-chats.md).
- La migración 0035 agrega `chat_goal`: como mucho un objetivo por chat, con su estado, topes y consumo en un documento JSON (`data`); se borra con el chat. [ADR-0032](adr/0032-objetivos-que-siguen-solos.md).
- `seq` es un cursor global creciente sin reutilización (`INTEGER PRIMARY KEY AUTOINCREMENT`); no usarlo como contador de intentos. Índices para listar tareas por conversación y eventos por intento. Los snapshots leen proyección y cursor en una misma transacción. La retención no borra eventos sueltos: elimina tareas sin intentos activos cuyo último intento terminó antes del corte, con todo su historial, y publica una lápida `task_deleted` por tarea. También borra, por lotes, ejecuciones de agentes, llamadas de `tool_call` y ejecuciones de workflows terminadas. Nunca alcanza a mensajes, memorias, trabajo en curso ni a lo vinculado con un chat fijado.
- `TASK_EVENT.event_type` distingue `state_changed`, `stage_changed` y `task_deleted` (lápida que se publica al borrar o purgar una tarea; la fila la retira la cascada). Los mensajes se guardan como clave localizable con argumentos, no como texto en un idioma fijo.
- El resultado se escribe con la transición a `completed` en la misma transacción. Solo una transición terminal es válida por intento. `result_json` guarda la salida validada completa; `references_json` contiene IDs (`F1:H2`) ya resueltos a ruta y rango de líneas; `validation_json` registra comprobaciones, reparación usada y referencias descartadas; `omissions_json` lista archivos o hunks excluidos y el motivo.
- `FEEDBACK` es opcional (QUAL-06) y no copia contenido. Exportar un caso al golden set es una operación aparte, fuera de esta base, con consentimiento explícito.
- Al eliminar una conversación, borrar mensajes en cascada y desvincular tareas por defecto (`SET NULL`). Si el usuario incluye las tareas, eliminar también sus intentos, eventos, resultados y feedback en la misma transacción. Una tarea activa debe quedar detenida antes de su eliminación.
- Guardar el objetivo y referencias mínimas, nunca el diff completo en el historial de tareas por defecto. El reintento de un diff vuelve a pedir selección y revisión del contenido. Las credenciales quedan fuera de SQLite, vinculadas por identificador de proveedor en el almacén del SO.

## Perfiles, catálogo, MCP, memoria, orquestación, workflows y proyectos

```mermaid
erDiagram
    CATALOG_ITEM ||--o| MCP_SERVER : item_id
    CATALOG_ITEM ||--o| SKILL : item_id
    SKILL ||--o{ SKILL_VERSION : versions
    CATALOG_ITEM ||--o{ CATALOG_ASSIGNMENT : item_id
    PROFILE o|--o{ CATALOG_ASSIGNMENT : profile_id
    MCP_SERVER ||--o{ MCP_TOOL : item_id
    MCP_SERVER ||--o{ MCP_GRANT : item_id
    MCP_SERVER ||--o| MCP_SERVER_INFO : item_id
    MCP_SERVER ||--o{ MCP_SKILL_GRANT : item_id
    MCP_SERVER ||--o{ WORKFLOW_TOOL_GRANT : item_id
    WORKFLOW ||--o{ WORKFLOW_TOOL_GRANT : workflow_id
    MEMORY_ITEM ||--o{ MEMORY_LINK : from_id
    MEMORY_ITEM ||--o{ MEMORY_LINK : to_id
    AGENT ||--o{ AGENT_RUN : agent_id
    AGENT_RUN o|--o{ AGENT_RUN : parent_run_id
    AGENT_RUN ||--o{ AGENT_RUN_STEP : run_id
    AGENT ||--o{ AGENT_TRIGGER : agent_id
    WORKFLOW ||--o{ WORKFLOW_VERSION : workflow_id
    WORKFLOW ||--o{ WORKFLOW_RUN : workflow_id
    WORKFLOW_RUN ||--o{ WORKFLOW_STEP : run_id
    WORKFLOW_RUN ||--o{ WORKFLOW_LLM_CHARGE : run_id
    WORKFLOW ||--o{ WORKFLOW_STATE : workflow_id
    WORKFLOW ||--o{ WORKFLOW_TRIGGER_STATE : workflow_id

    CATALOG_ITEM {
      TEXT id PK
      TEXT name
      TEXT kind
      TEXT version
      INTEGER read_only
    }
    PROFILE {
      TEXT id PK
      TEXT name
      TEXT kind
      TEXT provider_id
      TEXT model
      TEXT reasoning
      TEXT prompt
      INTEGER expires_at
      TEXT created_at
    }
    CATALOG_ASSIGNMENT {
      TEXT profile_id PK
      TEXT item_id PK, FK
    }
    MCP_SERVER {
      TEXT item_id PK, FK
      TEXT registration UK
      TEXT definition
    }
    MCP_TOOL {
      TEXT item_id PK, FK
      TEXT name PK
      TEXT descriptor
      INTEGER enabled
    }
    MCP_SERVER_INFO {
      TEXT item_id PK, FK
      TEXT instructions
    }
    MCP_GRANT {
      TEXT item_id PK, FK
      TEXT tool PK
      TEXT descriptor
      INTEGER granted_at
    }
    MCP_SKILL_GRANT {
      TEXT item_id PK, FK
      TEXT uri PK
      TEXT manifest
      INTEGER granted_at
    }
    WORKFLOW_TOOL_GRANT {
      TEXT workflow_id PK, FK
      TEXT item_id PK, FK
      TEXT tool PK
      TEXT descriptor
    }
    ACTION_GRANT {
      TEXT key PK
      TEXT label
      INTEGER granted_at
    }
    APPROVAL_DEFAULT {
      INTEGER id PK
      TEXT level
    }
    MEMORY_ITEM {
      TEXT id PK
      TEXT category
      TEXT title
      TEXT content
      TEXT origin
      TEXT source_conversation_id
      INTEGER expires_at
      INTEGER created_at
    }
    MEMORY_LINK {
      TEXT from_id PK, FK
      TEXT to_id PK, FK
      TEXT relation PK
      INTEGER created_at
    }
    SKILL {
      TEXT item_id PK, FK
      TEXT instructions
      TEXT origin
      INTEGER approved
      INTEGER updated_at
      INTEGER archived
      INTEGER last_used
      TEXT project_id
      TEXT agent_id
    }
    SKILL_VERSION {
      TEXT item_id PK, FK
      INTEGER version PK
      TEXT instructions
      INTEGER approved
      INTEGER created_at
    }
    TOOL_CALL {
      TEXT id PK
      TEXT profile_id
      TEXT item_id
      TEXT version
      TEXT tool
      INTEGER approved
      TEXT state
      INTEGER started_at
      INTEGER finished_at
    }
    AGENT {
      TEXT id PK
      TEXT name UK
      TEXT role
      TEXT system_prompt
      TEXT model
      INTEGER max_steps
      INTEGER can_delegate
      TEXT profile_id
      INTEGER temporary
      INTEGER created_at
      INTEGER updated_at
    }
    AGENT_RUN {
      TEXT id PK
      TEXT agent_id FK
      TEXT parent_run_id FK
      TEXT conversation_id FK
      TEXT approval
      TEXT source
      TEXT root_source
      TEXT goal
      TEXT state
      TEXT result
      TEXT error
      INTEGER steps
      TEXT provider
      TEXT model
      INTEGER input_tokens
      INTEGER output_tokens
      INTEGER tokens_estimated
      TEXT profile_id
      TEXT reasoning
      INTEGER created_at
      INTEGER started_at
      INTEGER finished_at
      TEXT result_task
      TEXT result_schema
      TEXT result_report
    }
    MESSAGE_USAGE {
      TEXT message_id PK, FK
      TEXT provider
      TEXT model
      INTEGER input_tokens
      INTEGER output_tokens
      INTEGER tokens_estimated
    }
    RUN_LIMIT {
      INTEGER id PK
      INTEGER max_secs
      INTEGER max_tokens
    }
    AGENT_RUN_STEP {
      TEXT run_id PK, FK
      INTEGER ordinal PK
      TEXT kind
      TEXT text
      INTEGER created_at
    }
    AGENT_TRIGGER {
      TEXT id PK
      TEXT kind
      TEXT name
      TEXT agent_id FK
      TEXT prompt
      TEXT cron
      TEXT event
      INTEGER enabled
      TEXT origin
      INTEGER approved
      TEXT approval
      INTEGER next_run_at
      INTEGER last_run_at
      INTEGER pending_at
      INTEGER pending_until
      TEXT pending_reason
      INTEGER last_skip_at
      TEXT last_skip_reason
      INTEGER created_at
    }
    WORKFLOW {
      TEXT id PK
      TEXT name
      TEXT status
      TEXT origin
      INTEGER current_version
      INTEGER created_at
      INTEGER updated_at
    }
    WORKFLOW_VERSION {
      TEXT workflow_id PK, FK
      INTEGER version PK
      TEXT definition
      TEXT hash
      TEXT author
      INTEGER created_at
    }
    WORKFLOW_RUN {
      TEXT id PK
      TEXT workflow_id FK
      INTEGER version
      TEXT hash
      TEXT trigger_kind
      TEXT state
      INTEGER dry_run
      TEXT inputs
      TEXT trigger
      TEXT output
      TEXT error
      INTEGER duration_ms
      INTEGER tokens
      TEXT resumed_from
      INTEGER started_at
      INTEGER ended_at
    }
    WORKFLOW_STEP {
      TEXT run_id PK, FK
      INTEGER seq PK
      TEXT path UK
      TEXT node_id
      TEXT node_type
      INTEGER attempt UK
      TEXT state
      TEXT input
      TEXT output
      TEXT error
      TEXT ports
      INTEGER duration_ms
      INTEGER tokens
      INTEGER untrusted
      TEXT note
      TEXT idempotency_key
      INTEGER started_at
    }
    WORKFLOW_LLM_CHARGE {
      TEXT id PK
      TEXT run_id FK
      TEXT workflow_id
      INTEGER admitted_at
      INTEGER tokens
      INTEGER settled
    }
    WORKFLOW_STATE {
      TEXT workflow_id PK, FK
      TEXT key PK
      TEXT value
      INTEGER updated_at
    }
    WORKFLOW_TRIGGER_STATE {
      TEXT workflow_id PK, FK
      TEXT trigger_id PK
      INTEGER version
      INTEGER next_fire_at
      INTEGER last_measurement_at
      INTEGER measurements
      TEXT last_error
      TEXT poll
      INTEGER pending_at
      INTEGER pending_until
      TEXT pending_reason
      INTEGER last_skip_at
      TEXT last_skip_reason
    }
    WORKFLOW_SCHEDULER {
      INTEGER id PK
      INTEGER paused
      INTEGER runs_per_hour
      INTEGER simultaneous
    }
    REMINDER {
        INTEGER id PK
        TEXT text
        INTEGER at
        INTEGER created_at
        INTEGER fired_at
        INTEGER claimed_at
        INTEGER lost_at
    }
    PROJECT {
      TEXT id PK
      TEXT name UK
      TEXT path UK
      INTEGER created_at
    }
```

- `profile` guarda solo permanentes y temporales (estos con prompt propio y vencimiento); los predefinidos (`predefined-rapido`, `predefined-profundo`) se derivan al arrancar y nunca se guardan. Un perfil combina proveedor, modelo y nivel de razonamiento. Los ids se liberan al borrar, sin transferir asignaciones al próximo titular (disparadores `profile_cleanup` y `profile_initial_permissions`).
- `catalog_item` es un servidor MCP o una skill, con versión y marca de solo lectura. `catalog_assignment` es el par (perfil, ítem): selecciona una capacidad, no autoriza una ejecución, y no tiene clave foránea al perfil porque también alcanza a los predefinidos. Revocar borra el par al instante.
- Las herramientas (`mcp_tool`) cuelgan de su servidor y no son ítems del catálogo. No se versionan: al redescubrir, un descriptor cambiado reemplaza al anterior y deja la herramienta deshabilitada; la trazabilidad queda en `tool_call.version`. Las skills guardan sus textos anteriores en `skill_version` (migración 0036), pueden archivarse y limitarse a un proyecto o a un agente ([ADR-0034](adr/0034-lecciones-de-los-chats.md)).
- `tool_call` no tiene claves foráneas: la auditoría sobrevive a la baja del servidor o del perfil. Los disparadores `revoke_mcp_assignment`, `revoke_mcp_profile`, `disable_mcp_tool` y `remove_mcp_tool` marcan como `revoked` las llamadas pendientes o en curso.
- `agent_run` guarda proveedor, modelo y consumo, pero no la versión del prompt.

| Clave foránea | Al borrar el origen |
|---|---|
| `task.conversation_id` → `conversation` | `SET NULL` (la tarea queda sin conversación) |
| `attempt.task_id` → `task` | `CASCADE` |
| `task_event.attempt_id`, `task_result.attempt_id` → `attempt` | `CASCADE` |
| `feedback.task_id` → `task`, `feedback.attempt_id` → `attempt` | `CASCADE` |
| `message.conversation_id` → `conversation` | `CASCADE` |
| `conversation.project_id` → `project` | `SET NULL` |
| `message_usage.message_id` → `message` | `CASCADE` |
| `catalog_assignment.item_id` → `catalog_item` | `CASCADE` (`profile_id` no tiene clave foránea) |
| `mcp_server.item_id` → `catalog_item` | `CASCADE` |
| `mcp_tool.item_id` → `mcp_server` | `CASCADE` |
| `skill.item_id` → `catalog_item` | `CASCADE` |
| `skill_version.item_id` → `skill` | `CASCADE` |
| `mcp_server_info`, `mcp_grant`, `mcp_skill_grant`, `workflow_tool_grant` (`item_id`) → `mcp_server` | `CASCADE` |
| `workflow_tool_grant.workflow_id` → `workflow` | `CASCADE` |
| `memory_link.from_id`, `memory_link.to_id` → `memory_item` | `CASCADE` (`memory_item.source_conversation_id` no tiene clave foránea) |
| `tool_call` | sin claves foráneas |
| `agent_run.agent_id` → `agent` | `CASCADE` |
| `agent_run.parent_run_id` → `agent_run` | `SET NULL` |
| `agent_run.conversation_id` → `conversation` | `SET NULL` |
| `agent_run_step.run_id` → `agent_run` | `CASCADE` |
| `agent_trigger.agent_id` → `agent` | `CASCADE` |
| `workflow_version.workflow_id` → `workflow` | `CASCADE` |
| `workflow_run.workflow_id` → `workflow` | `CASCADE` |
| `workflow_step.run_id` → `workflow_run` | `CASCADE` |
| `workflow_llm_charge.run_id` → `workflow_run` | `CASCADE` |
| `workflow_state.workflow_id` → `workflow` | `CASCADE` |
| `workflow_trigger_state.workflow_id` → `workflow` | `CASCADE` |

## Fuera de la base

Las copias para deshacer cambios en archivos no son tablas: viven en `<datos>\undo\`
(`objects/`, `sets/`, `pending/`; [ADR-0027](adr/0027-deshacer-cambios-del-agente-en-archivos.md)).

Las imágenes adjuntas tampoco: son archivos en `<datos>\images\<conversación>\` que el mensaje
nombra en su contenido ([ADR-0028](adr/0028-imagenes-en-el-chat.md)).

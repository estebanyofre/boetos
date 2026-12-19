# Glosario de Boetos

| Término | Significado |
|---|---|
| Conversación | Intercambio de mensajes entre el usuario y Boetos. Puede originar varias tareas. |
| Tarea | Pedido con un objetivo, un estado observable y, si termina correctamente, un resultado. Puede existir sin conversación. |
| Intento | Una ejecución concreta de una tarea. Reintentar crea un nuevo intento y conserva lo ocurrido en el anterior. |
| Estado | Situación del ciclo de vida de un intento (`queued`, `running`, `cancelling`, `completed`, `failed`, `cancelled`, `interrupted`). Determina qué transiciones son válidas. |
| Etapa | Fase observable dentro de un intento `running` (por ejemplo `preparing_input`, `streaming`, `verifying`). Informa qué está ocurriendo sin cambiar las reglas de transición ni inventar porcentajes. |
| Evento | Registro persistido de un cambio de estado o de etapa, con secuencia global y versión de contrato. La UI y el avatar solo proyectan eventos. |
| Gesto | Interacción directa con el avatar (clic, arrastre, «colgado», suelta) controlada por el host. Afecta solo la presentación, nunca el estado de las tareas. |
| Subtarea | Tarea con un objetivo acotado que contribuye a una tarea principal. |
| Grupo | Fragmentos de un diff que viajan juntos en una petición al modelo, con su manifiesto y las únicas referencias que esa respuesta puede citar. |
| Adaptador interno | Ejecución de una subtarea de revisión limitada a un grupo del plan confirmado. No accede a archivos ni comandos: recibe texto delimitado y su respuesta se valida antes de consolidar. |
| Agente | Ejecutor que puede interpretar un objetivo y decidir pasos dentro de sus capacidades autorizadas. |
| Coordinador | Agente principal y único punto de entrada de las solicitudes del usuario. Resuelve o delega en subagentes y consolida resultados. No confundir con el servicio de tareas. |
| Servicio de tareas | Conjunto de casos de uso Rust que inicia, cancela, recupera y proyecta tareas. Es código determinista, no un agente. |
| Subagente | Instancia de un perfil que ejecuta una subtarea delegada por el Coordinador. |
| Perfil | Configuración versionada de un agente: propósito, prompt de sistema, modelo, herramientas, skills y límites. Puede ser permanente o temporal. |
| Skill | Paquete revisable de instrucciones y recursos asignable a perfiles. No concede permisos ni ejecuta código al instalarse. |
| Paquete de terceros | Conjunto de recursos de personaje o conector con manifiesto versionado, licencia y firma que cubre los metadatos y archivos. |
| Catálogo | Conjunto de servidores MCP, herramientas y skills instalados, con su estado de habilitación y versión. |
| Proveedor | Entorno local o remoto que ofrece acceso a uno o más modelos. |
| Agente principal | El agente configurable (Boetos) con el que habla el chat. Coordina subagentes, programa schedules y hooks y propone skills; solo dispone de las acciones internas del protocolo `boetos-action`. |
| Ejecución | Trabajo de un agente sobre un objetivo, con estado (`queued`, `running`, `completed`, `failed`, `cancelled`) y un registro paso a paso observable. No es una tarea del servicio de tareas. |
| Acción | Pedido de un modelo al anfitrión escrito como bloque `boetos-action`; el anfitrión decide si lo permite. |
| Schedule | Disparador periódico (mínimo 60 s) que despierta a un agente con un prompt. |
| Hook | Disparador que despierta a un agente cuando ocurre un evento interno (arranque, ejecución terminada o fallida, mensaje, trabajo de terminal terminado, fallido o sin salida). |
| Proyecto | Carpeta de trabajo registrada por la persona; las herramientas de terminal se lanzan dentro de ella. |
| Trabajo de terminal | Ejecución de `claude`, `codex` u `opencode` en la carpeta de un proyecto, con su salida vigilada. Los propuestos por un agente esperan aprobación. || Herramienta | Operación concreta que un agente puede solicitar. |
| Permiso | Autorización delimitada para una operación, un recurso y una vigencia. |
| Aprobación | Decisión del usuario sobre una solicitud concreta. |
| Referencia | Vínculo verificable entre una afirmación del resultado y un fragmento de la entrada (por ejemplo, archivo y hunk de un diff). |
| Validación | Comprobación determinista de la salida del modelo (esquema, referencias, idioma) antes de confirmarla como resultado. |
| Resultado | Entregable validado y confirmado de una tarea; una salida parcial o sin validar no equivale a un resultado final. |
| Golden set | Conjunto versionado de casos de evaluación con entradas y expectativas verificables, usado para medir la calidad de las respuestas. |
| Espacio de trabajo | Recurso o conjunto de recursos que el usuario autoriza para una tarea. |
| Interrupción | Fin de un intento por pérdida de sesión o ausencia de confirmación del ejecutor. No equivale a una cancelación confirmada. |

# Glosario de Boetos

Lenguaje común del dominio. Cuando el código y un documento de diseño usan la misma palabra con sentidos distintos, la fila lo aclara con «no confundir con».

| Término | Significado |
|---|---|
| Conversación | Intercambio de mensajes entre el usuario y Boetos. Puede originar varias tareas. |
| Tarea | Pedido con un objetivo, un estado observable y, si termina correctamente, un resultado. Puede existir sin conversación. |
| Intento | Una ejecución concreta de una tarea del servicio de tareas. Reintentar crea un nuevo intento y conserva lo ocurrido en el anterior. No es lo mismo que una ejecución de agente. |
| Estado | Situación del ciclo de vida de un intento (`queued`, `running`, `cancelling`, `completed`, `failed`, `cancelled`, `interrupted`). Determina qué transiciones son válidas. |
| Etapa | Fase observable dentro de un intento `running` (por ejemplo `preparing_input`, `streaming`, `verifying`, `delegating`). Informa qué está ocurriendo sin cambiar las reglas de transición ni inventar porcentajes. |
| Evento | Registro persistido de un cambio de estado, de etapa o de la baja de una tarea, con secuencia global y versión de contrato. La UI y el avatar solo proyectan eventos. No confundir con los eventos internos que escuchan los hooks ni con los avisos que el host envía al panel. |
| Tema de personaje | Carpeta (	heme.json + character.svg) que define un asistente: su dibujo, la paleta de la app, el efecto de inicio y el sonido. Los integrados no se borran; los de la persona viven en <datos>\themes\. No confundir con las skills del producto ni con las skills del agente de código. Ver [ADR-0006](Docs/adr/0006-temas-de-personaje.md). |
| Gesto | Interacción directa con el avatar (clic, arrastre, «colgado», suelta) controlada por el host. Afecta solo la presentación, nunca el estado de las tareas. |
| Grupo | Fragmentos de un diff que viajan juntos en una petición al modelo, con su manifiesto y las únicas referencias que esa respuesta puede citar. |
| Subtarea | En una revisión dividida, la llamada al proveedor que corresponde a un grupo, dentro de un mismo intento. No es una tarea aparte: se registra en el resultado de validación con la tarea y el intento padres. |
| Adaptador interno | Ejecución de una subtarea de revisión limitada a un grupo del plan confirmado. No accede a archivos ni comandos: recibe texto delimitado y su respuesta se valida antes de consolidar. |
| Valoración | Valoración de la persona sobre un resultado confirmado: `up` o `down`, con motivo opcional. Una por intento; guardar de nuevo la reemplaza. Queda local. |
| Preferencia | Ajuste del host guardado por clave (idioma, proveedor, shell, retención, chat). Un valor ausente o inválido se lee como el predeterminado. |
| Agente | Agente configurable: nombre, prompt de sistema, modelo, límite de vueltas por ejecución y permiso para delegar. Su rol es `main` o `sub`. |
| Agente principal | El único agente con rol `main`; habla con la persona y coordina. |
| Agente temporal | Subagente que Boetos crea para una sola tarea: admite una ejecución y al terminar deja de listarse; su historial se conserva. No confundir con perfil temporal, que es un perfil de modelo con vencimiento. |
| Coordinador | Agente principal y único punto de entrada de las solicitudes del usuario. Resuelve o delega en subagentes y consolida resultados. No confundir con el servicio de tareas ni con el coordinador de revisión, que es código: reparte una revisión por grupos dentro de un mismo intento. |
| Subagente | Agente con rol `sub`: ejecuta lo que le delega otro agente, registrado como ejecución hija. |
| Ejecución | Una vuelta de un agente sobre un objetivo, con estado propio (`queued`, `running`, `completed`, `failed`, `cancelled`) y origen (`chat`, `schedule`, `hook`, `delegate`). No pasa por el servicio de tareas; una delegación crea una ejecución hija. |
| Paso | Línea del registro observable de una ejecución: texto del modelo, acción pedida, resultado devuelto por el anfitrión o nota del sistema. |
| Servicio de tareas | Conjunto de casos de uso Rust que inicia, cancela, recupera y proyecta tareas. Es código determinista, no un agente. |
| Perfil | Par proveedor y modelo con un nivel de razonamiento, que recibe asignaciones del catálogo. Clases: predefinido (derivado al arrancar, no se guarda), permanente y temporal (con prompt propio y vencimiento). Un agente puede tener uno: corre con su modelo, su nivel y sus capacidades asignadas; sin perfil usa las del predefinido Rápido. |
| Skill | Texto de solo instrucciones que se suma al contexto de los agentes. No contiene código ni concede permisos. La que crea un agente pide permiso según el nivel de aprobación. |
| Skill aprendida | La que guarda la app cuando el modelo corrige una acción que había armado mal. Su texto sale del catálogo de acciones. |
| Catálogo | Conjunto de servidores MCP y skills instalados (ítems del catálogo) y sus asignaciones por perfil. Las herramientas cuelgan de cada servidor y no son ítems. No confundir con catálogo evaluado: los modelos que Boetos probó y puede ofrecer como predeterminados. |
| Paquete de terceros | Conjunto de recursos de personaje o conector con manifiesto versionado, licencia y firma que cubre los metadatos y archivos. |
| Proveedor | Entorno local o remoto que ofrece acceso a uno o más modelos. |
| Servidor MCP | Programa local que Boetos lanza, aislado o en modo de confianza, o servicio remoto por HTTP que ofrece herramientas. Su configuración se guarda sin credenciales y registrarlo no concede nada. |
| Fuente web leída | Dirección final de una página pública que el agente leyó con éxito; aparece en «Páginas leídas» del panel y del teléfono. Un candidato de SearXNG todavía no es una fuente leída. |
| Motor de voz | Implementación intercambiable de reconocimiento (STT) o síntesis (TTS) de voz, elegida por identificador en el registro (OpenAI, Gemini, sistema…). |
| Tope de ejecución | Tiempo y tokens máximos de cada ejecución de un agente o respuesta del chat. Al pasarse, se detiene con un error claro. |
| Retención | Días de actividad terminada que se conservan. De fábrica, todo. No alcanza a mensajes, memorias ni chats fijados. |
| Nivel de aprobación | Cuándo pide permiso el agente en un chat o automatización: Manual (siempre), Semiautomático (para lo que cambia algo) o Automático (nunca). |
| Permiso «siempre» | Decisión de la persona de no volver a preguntar por una acción o herramienta en Semiautomático. Se revoca en Ajustes. |
| Memoria | Dato persistente del agente con categoría, vida mínima de 30 días (después temporal o permanente), conversación de origen y relaciones con otras memorias. |
| Memoria de chats | Recuperación de mensajes anteriores por palabras o significado, con chat y fecha de origen. Usa el historial y su índice local; es distinta de los recuerdos persistentes del agente. |
| Herramienta | Operación que anuncia un servidor MCP y que un perfil puede llamar con asignación, habilitación y confirmación de la persona. Lo que el servidor declara sobre ella es una pista, no una garantía. No confundir con acción. |
| Habilitación | Marca explícita por herramienta: descubrirla no la habilita, y un descriptor cambiado la deshabilita hasta que se revise. |
| Asignación | Par (perfil, ítem del catálogo). Selecciona una capacidad; no es una autorización de ejecución. |
| Revocación | Quitar una asignación. Es inmediata y deja sin efecto las llamadas pendientes o en curso de ese par. |
| Llamada a herramienta | Registro de una llamada: quién la pidió, qué herramienta y en qué versión, si hubo confirmación, estado y tiempos. Nunca guarda argumentos ni respuestas. |
| Permiso | Autorización delimitada para una operación, un recurso y una vigencia. Hoy se expresa como asignaciones del catálogo y como la decisión que el núcleo toma en cada llamada. |
| Aprobación | Decisión del usuario sobre una solicitud concreta (por ejemplo, una llamada a herramienta con ciertos argumentos). |
| Pendiente de aprobación | Estado de un schedule, hook o skill creado por un agente: no se dispara ni se inyecta hasta que la persona lo aprueba. |
| Origen | Quién creó un elemento: la persona (`user`) o un agente (`agent`). |
| Disparador | Schedule o hook que despierta a un agente con un prompt. No confundir con el disparador de un workflow (ver abajo). |
| Workflow | Grafo acíclico de nodos con disparadores, entradas, permisos y versiones inmutables (`boetos.workflow/v1`). Convive con los schedules y hooks: no los reemplaza ([ADR-0008](Docs/adr/0008-workflows.md)). |
| Nodo | Un paso de un workflow: una instancia de un componente con sus parámetros. Lee datos de lo que corre antes que él (`nodes.<id>.output`). |
| Pausa | Paso `human.*` que detiene un run en `waiting_for_human` hasta que la persona responde en la ventana de workflows o vence el plazo. Sobrevive a un reinicio. |
| Componente | Ficha del catálogo que define un tipo de nodo o de disparador (`flow.if`, `notify.toast`): esquema de parámetros, forma de la salida, ejemplo, riesgo y permisos que exige. Se identifica por `tipo@versión`. |
| Mirada | Lectura de los elementos de una ventana autorizada; un clic o una escritura valen solo sobre la última ([ADR-0038](Docs/adr/0038-usar-la-pc.md)). |
| Observación | Registro local, cifrado y de 7 días de las ventanas usadas, para encontrar repeticiones ([ADR-0039](Docs/adr/0039-descubrir-que-automatizar.md)). |
| Contacto | Otra persona con su propio Boetos, vinculada comparando un código; sin permisos de fábrica ([ADR-0040](Docs/adr/0040-contactos-entre-personas.md)). |
| Navegador controlado | Edge con perfil propio que el agente maneja en un chat; las claves no pasan por el modelo ([ADR-0041](Docs/adr/0041-navegador-controlado-y-claves.md)). |
| Catálogo de componentes | Registro de componentes que el agente consulta con una búsqueda, en vez de recibirlos todos en el prompt. No es el catálogo de servidores MCP y skills. |
| Puerto | Salida con nombre de un nodo (`true`/`false` de un `flow.if`, `each`/`done` de un `flow.for_each`). Una arista sale de un puerto. |
| Sondeo | Disparador de workflow que mide algo cada cierto tiempo y sigue solo si el resultado cambió (`trigger.poll`). |
| Traza | Lo que un run de un workflow hizo, paso por paso (entrada, salida, error, intentos, duración); la ventana de workflows la dibuja sobre el lienzo para mostrar el camino recorrido ([ADR-0009](Docs/adr/0009-editor-visual-de-workflows.md)). |
| Fijar salida | En el editor de workflows, devolver un JSON dado en lugar de ejecutar un nodo, solo en ensayos en seco (`pinned`). |
| Detección de cambio | Regla de un sondeo para decidir si hay novedad: `changed` (valor distinto), `unique` (id no visto) o `greatest` (supera al mayor visto). |
| Cebado | Primera medición de un sondeo al activar su workflow: guarda el valor como referencia y no dispara (`prime_on_enable`). |
| Cursor (del planificador) | Próxima fecha y estado persistidos de un disparador con tiempo. Al cambiar la versión del workflow se descarta. |
| Recuperación (`catchup`) | Qué hace `trigger.schedule` con los disparos perdidos con el equipo apagado o suspendido: `skip` los descarta, `once` corre uno, `all` los recupera todos (con tope). |
| Riesgo (de un componente) | Lo que un componente puede causar: `read`, `notify`, `local_write`, `external` o `destructive`. El de un workflow es el máximo de sus nodos. |
| Run de workflow | Una ejecución de un workflow con la versión exacta con que arrancó. No es una ejecución de agente (`agent_run`). |
| Recordatorio | Aviso de una sola vez a una fecha y hora, que suena en la PC y en los teléfonos que lo copiaron. A diferencia de un schedule, no despierta a ningún agente. |
| Schedule | Disparador periódico: repite un prompt cada cierto intervalo (mínimo 60 segundos). |
| Hook | Disparador que reacciona a un evento interno. |
| Evento de hook | Suceso interno que un hook puede escuchar: `app_started`, `run_completed`, `run_failed`, `conversation_message`. |
| Grupo de acciones | Acciones de un mismo tema que se le ofrecen juntas al modelo; pide los que le faltan con `load_actions`. |
| Acción | Pedido del modelo, como función nativa o en un bloque `boetos-action`; el anfitrión lo interpreta, decide si lo permite y le devuelve el resultado. No confundir con herramienta. |
| Proyecto | Carpeta de trabajo registrada por la persona, con nombre único y ruta absoluta. Fuera de sus chats, Boetos solo la mira. |
| Chat de proyecto | Conversación vinculada a un proyecto: el agente recibe su `AGENTS.md` y puede leer, editar y ejecutar en esa carpeta según el nivel del chat ([ADR-0019](Docs/adr/0019-chats-de-proyecto.md)). |
| Cambios de una respuesta | Los archivos que el agente creó, modificó o borró en una respuesta, con su copia anterior. Solo la persona los deshace o rehace ([ADR-0027](Docs/adr/0027-deshacer-cambios-del-agente-en-archivos.md)). |
| Imagen adjunta | PNG o JPEG que la persona suma a un mensaje. Se guarda sin metadatos y solo las del último mensaje se envían al modelo ([ADR-0028](Docs/adr/0028-imagenes-en-el-chat.md)). |
| Revisor de riesgos | Lo que mira cada acción con efectos en Automático: reglas fijas y, para lo dudoso, un modelo sin herramientas. Solo endurece ([ADR-0031](Docs/adr/0031-revisor-de-riesgos.md)). |
| Objetivo | Lo que un chat persigue vuelta tras vuelta hasta que una comprobación lo da por cumplido, con topes propios ([ADR-0032](Docs/adr/0032-objetivos-que-siguen-solos.md)). |
| Resumen de la mañana | Hasta cinco tarjetas diarias armadas con lo local, en un chat fijado; solo lee ([ADR-0033](Docs/adr/0033-resumen-de-la-manana.md)). |
| Lección | Una skill que salió de un chat: pendiente de aprobación, con versiones y limitada a un proyecto o agente ([ADR-0034](Docs/adr/0034-lecciones-de-los-chats.md)). |
| Componente | Gráfico, tabla, comparación o formulario que el agente describe con datos y Boetos dibuja en el chat ([ADR-0035](Docs/adr/0035-componentes-declarativos-en-el-chat.md)). |
| Referencia | Vínculo verificable entre una afirmación del resultado y un fragmento de la entrada (por ejemplo, archivo y hunk de un diff). |
| Validación | Comprobación determinista de la salida del modelo (esquema, referencias, idioma) antes de confirmarla como resultado. |
| Resultado | Entregable validado y confirmado de una tarea; una salida parcial o sin validar no equivale a un resultado final. No confundir con el resultado de una ejecución de agente, que es texto del modelo sin validar. |
| Golden set | Conjunto versionado de casos de evaluación con entradas y expectativas verificables, usado para medir la calidad de las respuestas. |
| Espacio de trabajo | Recurso o conjunto de recursos que el usuario autoriza para una tarea. Término previsto: todavía no tiene tipo propio; en la política de delegación se expresa como raíz de aislamiento y alcance concedido. |
| Interrupción | Fin de un intento por pérdida de sesión o ausencia de confirmación del ejecutor. No equivale a una cancelación confirmada. Las ejecuciones de agente no se interrumpen: al reabrir, las que quedaron a medias pasan a `failed`. |
| Cron | Expresión de horario de un schedule: 5 campos (`min hora día mes díaSemana`) o 6 con los segundos primero (`1 0 1 * * *`), en hora local. No se acepta más seguido que cada 60 s. |
| Nota de herramienta | Línea `> ⚙ descripción` que el host agrega a la respuesta cuando el agente usa una acción. El panel la dibuja como una pastilla aparte; no es texto del agente ni se lee en voz alta. |
| Bloque de preguntas | Preguntas que el agente le hace a la persona en un chat con la acción `ask_user`: de 1 a 6, cada una con título, pregunta, descripción y opciones de selección simple o múltiple; la última opción es siempre la respuesta libre. El host lo guarda dentro del mensaje (bloque `boetos-questions`) y la vuelta del modelo termina ahí. La persona contesta todas juntas en un mensaje con un bloque `boetos-answers`; si escribe otra cosa, el bloque queda descartado. No confundir con la aprobación. |
| Bandeja del agente (`agent_inbox`) | Entrega al panel de lo que un agente abre o dice por su cuenta: un chat nuevo (`new_chat`) y/o un texto para leer en voz alta (`speak`). Los schedules terminados la usan para dejar su resultado. |
| Push-to-talk | Atajo global (`BOETOS_TALK_SHORTCUT`, por defecto `Ctrl+Mayús+M`): mantenido, el panel dicta; al soltar, envía lo dicho. |
| Insignia de micrófono | Círculo rojo con micrófono sobre el avatar mientras el micrófono está abierto. |
| Sonidos del avatar | Sonidos sintetizados al cambiar de animación o al aparecer/desaparecer; se apagan y regulan en Ajustes › General. |
| Cuenta de ChatGPT (Sign in with ChatGPT) | Familia de proveedor que usa los modelos con el plan de ChatGPT de la persona, sin clave de API: inicia sesión en el sitio de OpenAI (PKCE y redirección de loopback) y los tokens se guardan en el almacén del SO. Ver [ADR-0010](Docs/adr/0010-cuenta-de-chatgpt.md). |
| Propuesta | Algo que el agente quiere hacer y que necesita a la persona (un ajuste sensible, agregar un servidor MCP, usar una herramienta). No se ejecuta: queda en el host y el chat muestra una tarjeta con «Aprobar» o «Rechazar». Viaja como bloque `boetos-proposal`; la decisión vuelve como `boetos-resolution`. |
| Permiso «siempre» | Permiso de la persona para que el agente use una herramienta MCP sin preguntar cada vez. Queda atado al descriptor de la herramienta (si el servidor la cambia, deja de regir) y se revoca en Ajustes → MCP. |
| Servidor MCP remoto | Servidor MCP al que Boetos habla por HTTP (https) en lugar de lanzar un programa; su token vive en el almacén del SO. No confundir con el servidor local, que es un proceso en el equipo.
| Servidor aislado | Servidor MCP local que en Windows corre dentro de un contenedor propio: solo ve su carpeta, su archivo, los programas que lo ejecutan, las carpetas permitidas y, si se le dio, internet. Es el modo de un servidor nuevo ([ADR-0016](Docs/adr/0016-aislamiento-de-servidores-mcp-locales.md)). No confundir con una carpeta de datos aislada (`BOETOS_DATA_DIR`), que es para pruebas. |
| Celular vinculado | Teléfono cuya llave pública la persona aceptó en la PC (QR y código de 6 dígitos). Lee y escribe en los chats, elige su nivel y proyecto y decide las tarjetas de acciones ([ADR-0018](Docs/adr/0018-acceso-desde-el-celular.md), [ADR-0020](Docs/adr/0020-el-telefono-decide-y-usa-los-niveles.md)). |
| Modo de confianza | Modo de un servidor MCP local que corre con todos los permisos de la persona, sin aislamiento. Lo elige la persona; el agente no puede pasarlo. |
| Carpeta permitida | Carpeta de la persona que un servidor aislado puede leer, o leer y escribir. No puede ser un disco entero, una ruta de red, la carpeta personal, una del sistema ni la de datos de Boetos. Quitarla retira el permiso. |

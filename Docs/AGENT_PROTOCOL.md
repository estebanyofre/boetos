# Coordinador, subagentes y catálogo

Boetos presenta **un único agente principal**, el Coordinador. Todas las solicitudes del usuario entran por él. El Coordinador puede resolver una tarea directamente o repartir subtareas entre varios subagentes; consolida los resultados y comunica el progreso. En la primera versión de delegación los subagentes no crean otros subagentes.

El Coordinador es un agente (modelo + perfil). El **servicio de tareas** es el código Rust que lo ejecuta, valida sus propuestas, persiste estados y emite eventos; ver [Glosario](../GLOSSARY.md) y [UML](UML.md).

**Estado actual (leído en el código de `develop`, sin ejecutar la app).** Lo que sigue describe el diseño previsto. Hoy conversan y se ejecutan los **agentes** (nombre, prompt de sistema, modelo, tope de vueltas y permiso para delegar): hay exactamente uno principal, y los subagentes dejan ejecuciones con referencia a la ejecución padre. Los **perfiles de modelo** combinan proveedor, modelo y nivel de razonamiento, pero no ejecutan modelos: solo administran asignaciones de servidores MCP y skills. El motor que ejecuta a los agentes es `Orchestrator` (`src-tauri/src/orchestrator.rs`). Cada sección marca con «Estado actual» lo que difiere del diseño.

## Perfiles e instancias

| Concepto | Comportamiento |
|---|---|
| Perfil del Coordinador | Perfil persistente único, editable por el usuario. |
| Perfil permanente de subagente | Perfil persistente y reutilizable, por ejemplo «Investigador» o «Redactor». Puede venir predefinido, crearlo el usuario o crearlo el Coordinador cuando prevé reutilizarlo. |
| Perfil temporal de subagente | Perfil que el Coordinador crea al vuelo para una subtarea concreta. Vive durante la tarea y no se incorpora automáticamente al catálogo de perfiles permanentes. |
| Instancia de subagente | Ejecución de un perfil para una subtarea, con identidad propia, versión de configuración, límite de duración y referencia a su tarea principal. |

Cada perfil declara nombre, propósito, **prompt de sistema**, modelo o adaptador, herramientas permitidas, skills permitidas y límites. Al despachar una subtarea, el runtime fija la versión de esa configuración para que una edición posterior no cambie silenciosamente una ejecución activa.

### Configuración del modelo por perfil

- El Coordinador y los perfiles de subagente, permanentes o temporales, permiten elegir **proveedor**, **modelo** y **nivel de razonamiento**. Cada selector depende del anterior: se muestran los modelos disponibles del proveedor y los niveles que admite el modelo elegido.
- «Predeterminado del proveedor» conserva el comportamiento del adaptador sin enviar un nivel explícito. Si el modelo no admite configurar el razonamiento, se muestra esa condición y se deshabilita el selector. Al cambiar de proveedor o modelo, se descartan las selecciones incompatibles.
- El host valida la combinación y guarda identificadores estables del proveedor, modelo y nivel. Al iniciar una ejecución fija los valores efectivos junto con la versión del perfil; si una opción guardada dejó de estar disponible, pide actualizarla antes de ejecutar. No cambia de proveedor, modelo ni modalidad de facturación automáticamente.

**Estado actual.** Los perfiles guardan proveedor, modelo y nivel, pero ninguna llamada al proveedor envía un nivel de razonamiento. Los agentes usan siempre el proveedor de conversación y solo pueden cambiar el modelo, que se escribe a mano y no se valida contra el catálogo de evaluados; sin proveedor configurado, la ejecución falla con `not_configured`. Al arrancar una ejecución, el motor lee el agente una sola vez y lo usa hasta que termina, pero la ejecución no guarda proveedor, modelo ni versión del prompt: queda su registro de pasos.

El Coordinador decide si reutiliza un perfil, crea uno temporal o guarda uno nuevo como permanente. Guardarlo conserva su configuración entre sesiones; la ejecución sigue iniciándose bajo demanda, con una tarea asignada. Los perfiles creados por el Coordinador aparecen en el catálogo con su origen y pueden editarse, desactivarse o eliminarse. Crear un perfil permanente no concede permisos nuevos ni modifica perfiles existentes; antes de usarlo en otra tarea se vuelve a comprobar el alcance autorizado para esa tarea.

**Estado actual.** El agente principal puede encargarle una ejecución a un agente existente o crear un subagente nuevo; ese subagente queda utilizable de inmediato, no puede delegar y no se distingue de los que crea la persona. No hay agentes temporales: lo que espera aprobación son los schedules, los hooks y las skills que propone. La persona puede habilitar la delegación en cualquier subagente desde Ajustes → Agentes y, desde entonces, ese subagente encarga ejecuciones a otros agentes, incluido el principal.

El prompt de sistema se compone de las instrucciones de la aplicación y las instrucciones del perfil. El objetivo de la subtarea y los resultados externos viajan como datos de entrada. El Coordinador puede proponer instrucciones para un perfil temporal, pero el núcleo valida la propuesta y conserva la autoridad sobre el alcance. Una skill puede aportar instrucciones y recursos; el prompt y las skills no conceden permisos.

**Estado actual.** El prompt de sistema es el del agente; si está vacío, el de la aplicación. Se le agregan la lista de acciones, los agentes disponibles (si el agente puede delegar) y todas las skills aprobadas, hasta 30 000 caracteres en total. La asignación de skills a perfiles se guarda, pero hoy no cambia el prompt de ningún agente.

## Protocolo de acciones

Cuando el modelo quiere actuar pide una **acción**; el anfitrión la interpreta, decide si la permite y le devuelve el resultado. Hay dos formas de pedirla, con las mismas acciones y las mismas reglas:

- **Funciones nativas** (Gemini): se declaran con su esquema en modo `VALIDATED`. Las partes del modelo, con sus firmas de razonamiento, se reenvían intactas, y cada llamada recibe su resultado. Si el modelo contesta HTTP 400, la conversación sigue con bloques de texto.
- **Bloques de texto** (los demás proveedores): un bloque `boetos-action` con un JSON de una línea.

El catálogo (`crates/boetos-tasks/src/action_catalog.rs`) es la fuente única de qué hace cada acción, cuándo usarla, qué significa cada parámetro y un ejemplo; de ahí salen la ayuda en texto, los esquemas y las correcciones. Agregar una acción sin documentarla hace fallar una prueba.

El modelo recibe siempre el grupo básico y pide el resto con `load_actions` (`mcp`, `workflows`, `automation`, `settings`, `projects`, `agents`, `memory`); los que se deducen de los últimos mensajes de la persona ya vienen cargados. Cargar un grupo no gasta una vuelta. No se ofrecen las de delegación a quien no puede delegar ni las que necesitan a la persona fuera de un chat.

La lista es cerrada: `load_actions`, `delegate`, `list_agents`, `list_runs`, `run_status`, `wait_run`, `cancel_run`, `create_agent`, `schedule`, `hook`, `save_skill`, `ask_user` ([preguntas a la persona](#preguntas-a-la-persona-ask_user)) y las de [proyectos y trabajos de terminal](#proyectos-y-trabajos-de-terminal). Se atienden hasta 4 acciones por respuesta.

### Correcciones y skills aprendidas

- **Qué se corrige:** una acción ilegible, desconocida o con parámetros incorrectos, una llamada que el proveedor descartó (`MALFORMED_FUNCTION_CALL`) y una respuesta vacía. Hay hasta 2 rondas más seguidas, con la explicación de la falla en las instrucciones; no gastan vueltas y las acciones ya ejecutadas conservan su resultado. Red, cuota, credenciales, bloqueos de contenido y cancelación no se reintentan por esta vía.
- **Qué se aprende:** la primera falla de una acción arma una lección en borrador que acompaña el reintento; la segunda refuerza la misma. Se guarda como skill («Cómo usar …») recién cuando el modelo logra armar esa acción; si no lo logra, se descarta. Si la skill ya existía de otro chat, se modifica. Con la autonomía apagada queda pendiente, también al modificarse.
- **Contenido:** el texto sale solo del catálogo. Nunca incluye lo que escribió el modelo ni contenido externo, porque una skill queda en todas las conversaciones. Una respuesta vacía no genera skill.
- `save_skill` con el nombre de una skill de un agente la reemplaza; las de la persona no se pueden cambiar así.

### Topes

Topes: 4 ejecuciones a la vez, 12 vivas (en cola o corriendo) y 1 a 20 vueltas de modelo por ejecución. No hay tope de tiempo ni de consumo por ejecución más allá del tiempo de inactividad del proveedor. Cancelar una ejecución detiene solo esa ejecución: las que delegó siguen hasta terminar o hasta que alguien las detenga, y no hay entrega automática de resultados (el agente principal los obtiene con `wait_run` o `run_status` dentro de su misma ejecución).

### Preguntas a la persona (`ask_user`)

Cuando el agente no puede seguir sin un dato, pide `ask_user` con un bloque de preguntas:

```json
{"action":"ask_user","questions":[{"header":"Destino","question":"¿A dónde?","description":"opcional","multiple":false,
  "options":[{"label":"Playa","description":"opcional"},{"label":"Montaña"}]}]}
```

- **Quién:** solo el agente que responde en un chat. A un subagente, un schedule o un hook se le contesta «no hay nadie a quien preguntar» y sigue con supuestos.
- **Normalización** (`normalize_questions`, en `boetos-tasks`): de 1 a 6 preguntas y de 2 a 6 opciones por pregunta; recorta largos (título 30, pregunta 300, descripción 400, opción 120 y su descripción 300 caracteres); descarta opciones vacías, repetidas o «Otra» escritas por el modelo; asigna ids (`q1…`, `a1…`) y agrega siempre al final la opción de texto libre (`id: "other"`, `free: true`, sin texto: el panel lo pone en el idioma de la persona). Un pedido fuera de esos topes vuelve al modelo como error, para que lo corrija.
- **Fin de la vuelta:** el bloque normalizado se agrega al mensaje del asistente como ```` ```boetos-questions ```` con el JSON de una línea (las comillas invertidas van escapadas como secuencia Unicode de JSON, barra invertida y `u0060`) y `converse_in` termina sin otra llamada al modelo. Se atiende un `ask_user` por respuesta; las demás acciones de esa respuesta se ejecutan, pero su resultado no vuelve al modelo.
- **Respuesta:** el panel muestra una pregunta por paso. Todas son obligatorias; se puede ir atrás y adelante, y al final hay un resumen con «Enviar respuestas». Ese botón manda **un** mensaje de la persona con ```` ```boetos-answers ```` y `{"block","answers":[{"id","header","question","selected":[textos],"other"}]}`; ese mensaje empieza la vuelta siguiente. Si la persona escribe un mensaje común, el bloque queda descartado.
- **Persistencia:** los dos bloques viven en el texto de los mensajes (sin migración): sobreviven al reinicio y el modelo los lee del historial. El host desarma (como ```` ```text ````) los bloques reservados que el modelo escriba por su cuenta. La voz lee las preguntas, nunca el JSON. Lo elegido antes de enviar se guarda en `localStorage` del panel (`boetos:ask:<id>`) y se borra al enviar.

## Ajustes y MCP por pedido (TK #48 a #51, [ADR-0007](adr/0007-agente-ajustes-y-mcp.md))

El agente del chat puede leer y cambiar ajustes y usar servidores MCP. Las acciones, solo dentro de un chat con la persona (subagentes y automatizaciones únicamente leen o usan lo que ya tiene «siempre»):

| Acción | Efecto |
|---|---|
| `get_settings` (`ids` opcional) | Lista ajustes con su valor, qué admiten y si piden confirmación. |
| `change_setting` (`id`, `value`) | Inofensivo: se aplica y el mensaje lleva un ```boetos-change``` con «Deshacer». Sensible (`chat.kind`, `chat.model`, `chat.base_url`, `autostart`): propuesta con «Aprobar / Rechazar». |
| `open_settings` (`tab`) | Abre una pestaña de Ajustes (p. ej. para que la persona cargue una clave). |
| `list_mcp_servers`, `list_mcp_tools` (`server`, `tool` opcionales) | Solo lectura. Con `tool`, la ficha completa de una herramienta: para qué sirve, efectos declarados, cada parámetro y el esquema. |
| `add_mcp_server` (`name`, `command`+`args` o `url`, `env`, `secrets`, `oauth_scopes`, `why`) | Propuesta. La tarjeta muestra el comando pedido y el que se ejecutará, o el dominio remoto, con su advertencia, y pide el valor de cada secreto y una casilla «dejar que el agente use este servidor». |
| `list_mcp_skills` (`server` opcional) / `load_mcp_skill` (`server`, `uri`, `file` opcional) | Listan y cargan las skills que publican los servidores asignados. La primera carga, y cada cambio del manifiesto, muestra una tarjeta. |
| `remove_mcp_server`, `set_mcp_tool` | Propuesta. |
| `call_mcp_tool` (`server`, `tool`, `arguments`) | Si un servidor local pide iniciar sesión en el navegador con vuelta a `localhost`, su proceso queda abierto hasta 5 min o hasta la próxima llamada. Si faltan argumentos o no son del tipo esperado, se rechaza con la ficha antes de pedir permiso. Con permiso «siempre» vigente se ejecuta; si no, propuesta con «Permitir esta vez / siempre / Rechazar». |

**Propuestas.** El host guarda lo pendiente en memoria (vence a la hora y no sobrevive a un reinicio) y agrega al mensaje un bloque ```boetos-proposal``` (JSON de una línea: `id`, `kind`, `title`, `rows`, `warning`, `secrets`, `assign`, `buttons`). La vuelta termina: se atiende una propuesta por respuesta. La persona decide en la tarjeta; el panel llama a `proposal_resolve` (solo panel) y manda su decisión como mensaje propio con ```boetos-resolution``` (`proposal`, `decision`, `ok`, `text`), que el agente lee en la vuelta siguiente. Un bloque de propuesta, cambio o resolución escrito por el modelo se neutraliza. Los valores secretos viajan solo de la tarjeta al host y van al almacén del SO; no aparecen en el mensaje de resolución.

**Siempre requiere aprobación, aunque la autonomía esté activa:** agregar o quitar un servidor, habilitar o deshabilitar una herramienta, llamar a una herramienta sin permiso «siempre» y los ajustes sensibles. **Fuera de alcance:** claves y credenciales, la autonomía, la retención del historial y los perfiles y asignaciones MCP (la asignación del servidor al agente la hace la persona con la casilla de la tarjeta).

**Permisos «siempre».** Tabla `mcp_grant` (migración 0013), atada a nombre y descriptor de la herramienta: si el servidor la cambia, deja de regir. Se listan y revocan en Ajustes → MCP → Permisos del agente (`mcp_grants`). `ToolGateway::agent_call` exige en el momento y cada 100 ms mientras corre que el servidor siga asignado al agente principal, la herramienta habilitada con el mismo descriptor y, si corresponde, el permiso vigente; deja registro en la auditoría con el perfil del agente.

**Servidores remotos.** `McpServerDefinition.url` (https, o http hacia loopback; sin usuario, consulta ni fragmento) usa el cliente `McpHttp` (Streamable HTTP, respuestas JSON o SSE, sin redirecciones, tope de 1 MiB). El token Bearer y los secretos de un servidor local se guardan en el almacén del SO por referencia (`mcp-<id>-<n>`) y se leen justo antes de cada llamada.

**Revisiones del protocolo (TK #86).** Los dos transportes sondean `server/discover` (`2026-07-28`, con `_meta` en cada petición y, por HTTP, `Mcp-Method`, `Mcp-Name` y `Mcp-Param-*`); si la respuesta no es de esa revisión, negocian con `initialize` (`2025-06-18` y anteriores). Un resultado que pide datos a la persona (`input_required`) es un error. Las skills y su aprobación están en [ADR-0012](adr/0012-skills-de-servidores-mcp.md).

**Inicio de sesión (TK #88, [ADR-0011](adr/0011-inicio-de-sesion-mcp.md)).** Con `oauth_scopes`, los secretos del remoto son `CLIENT_ID`, `CLIENT_SECRET` y `SESSION`: la persona carga los dos primeros y la app guarda el tercero después de iniciar sesión en el navegador (al aprobar `add_mcp_server` o `sign_in_mcp_server`, con 5 minutos de plazo). Antes de cada operación se canjea la sesión por un token de acceso que no se guarda.

## Disparadores

Un schedule despierta a un agente cada cierto tiempo (mínimo 60 segundos); un hook, cuando ocurre un evento interno: `app_started`, `run_completed`, `run_failed` o `conversation_message`, a los que se suman `cli_finished`, `cli_failed` y `cli_stalled` con los trabajos de terminal. Los que crea la persona nacen aprobados; los que propone un agente no se disparan hasta que se aprueban. Solo corren con la app abierta y comparten un tope de 30 disparos automáticos por hora.

Los workflows tienen sus propios disparadores y su propio planificador (TK #55, [ADR-0008](adr/0008-workflows.md)), con topes separados: `trigger.schedule` con cron y `catchup` (`skip`, `once`, `all`) para los disparos perdidos con el equipo apagado o suspendido, `trigger.interval` relativo al último run, `trigger.hook` con los mismos eventos más `workflow_finished` y `workflow_failed` (encadenar workflows sin ciclos), y `trigger.poll`, que mide cada cierto tiempo sin gastar al agente y solo dispara si el resultado cambió (`changed`, `unique`, `greatest`, con `for` y cebado al activar). Solo corren workflows en estado `active` y solo con la app abierta.

## Workflows pedidos al agente (TK #56)

El agente del chat principal puede descubrir y proponer workflows, solo dentro de un chat con la persona (como los ajustes y MCP; un subagente o una automatización no puede: la puerta `in_chat` de `perform_host` lo rechaza sin llegar al anfitrión). Hay ~37 componentes y no van en el prompt: el agente los **busca** (`find_components`, por palabras en español o inglés; sin consulta recibe el núcleo de 6), pide la ficha (`describe_component`), arma la definición, la **valida** (`validate_workflow`, errores con ruta JSON), la **ensaya en seco** (`dry_run_workflow`, sin efectos; con `mocks` se fijan salidas) y la **propone** (`propose_workflow`). Partir de una plantilla: `find_components {"category":"template"}`. Completan: `list_workflows`, `run_workflow` (solo `active`; es el `trigger.agent`), `workflow_runs` y `pause_workflow`. Cualquier otra acción sobre workflows pasa por el editor (TK #57/#58).

**Aprobación.** Proponer guarda el workflow en `draft` con origen `agent` y muestra una tarjeta en el chat con un resumen generado desde la definición (nunca por el modelo): disparadores, qué lee, qué escribe o avisa, a dónde envía, riesgo máximo, costo en modelo si usa LLM y la lista de permisos. Aprobar deja el workflow `approved` **y `active`** (al aprobar desde la tarjeta se acepta que corra; el editor podrá separar ambos pasos). Si la edición **amplía permisos** respecto de la versión guardada (rutas, dominios, herramientas MCP o el tope de tokens), vuelve a pedir aprobación aunque sea de bajo riesgo.

**Autonomía.** Con la autonomía activa, un workflow propuesto se aprueba y activa solo únicamente si su riesgo máximo es `read` o `notify` **y** no amplía permisos. Con riesgo `local_write`, `external` o `destructive` siempre pide aprobación (coherente con ADR-0007): la autonomía no aprueba sola lo que escribe, envía o borra.

## Panel de herramientas MCP y skills

**Aislamiento (Windows).** `McpStdio::isolated` lanza el servidor como AppContainer efímero sin capacidades (sin red ni acceso a archivos del usuario), dentro de un Job Object con terminación al cerrar y tope de 8 procesos. Copia el `.exe` a un directorio privado con DACL restringida, verifica el token antes de reanudar el hilo y falla sin ejecutar si no puede aplicar las restricciones; en otros sistemas rechaza el lanzamiento. Verificado con Node: lectura y escritura de archivos del usuario denegadas (`EPERM`), loopback sin conexión y descendientes terminados al cerrar la sesión. No se usa LPAC porque Node no arranca (`WSAStartup`). El panel manual sigue usando el modo de confianza; la ejecución autónoma debe usar `isolated`. El servidor aislado solo puede depender de su propio `.exe`. Ningún camino de la app usa todavía este lanzador: existe para la ejecución autónoma, que no está habilitada.

En **Ajustes → Servidores MCP**, ingresá el nombre, la versión, una ruta absoluta al ejecutable (`.exe` en Windows) y un argumento por línea, sin comillas de shell. Guardar no inicia el servidor. Seleccioná **Descubrir herramientas**, verificá la ruta y los argumentos antes de iniciarlo y revisá el esquema de cada herramienta. Habilitarla afecta a los perfiles con acceso al servidor. La asignación al perfil se administra por separado.

**Revisar llamada** envía un objeto JSON al host. `mcp_run` reserva una única llamada y entrega al panel por canal privado la configuración y los argumentos efectivos. `mcp_respond` requiere el identificador de esa solicitud; cerrar sin aprobar o esperar 90 segundos rechaza la llamada. Durante la ejecución se puede cancelar la llamada o revocar la asignación. El historial muestra las últimas 50 decisiones sin entradas ni respuestas. El avatar no tiene permisos para `mcp_manage`, `mcp_run` ni `mcp_respond`.

La pasarela SQLite `ToolGateway` admite acciones manuales sobre servidores locales de confianza. Registrar solo guarda la configuración (ruta absoluta y argumentos sin credenciales, en claro); descubrir ya ejecuta el servidor con los permisos del usuario. El host debe solicitar consentimiento para iniciar ese programa. Para invocar, el host recibe una vista de la acción y confirma una sola vez. La pasarela verifica perfil, modelo, asignación y habilitación, y compara el descriptor en el mismo proceso antes de enviar argumentos. Una revocación invalida la decisión en SQLite; durante la espera se verifica cada 100 ms y antes de entregar el resultado. Terminar el hijo directo no revierte efectos externos ni garantiza terminar descendientes. No se habilita esta vía para agentes con restricciones de archivos o red: requiere aislamiento adicional.

| Solapa de Ajustes | Operaciones previstas | Estado actual |
|---|---|---|
| Servidores MCP | Agregar y configurar servidores, comprobar la conexión, ver qué herramientas ofrecen, habilitar herramientas individuales, desactivar y eliminar; servidores locales o remotos, con revisión de cambios en su catálogo. | Solo servidores locales por stdio: registrar, descubrir, habilitar herramientas, deshabilitar y eliminar. |
| Skills | Crear o importar instrucciones y recursos revisables, editar, habilitar, desactivar y eliminar. Validar el contenido como datos; instalar una skill no ejecuta scripts ni instala dependencias. | Solo instrucciones: crear, aprobar las propuestas por agentes y eliminar. No hay recursos, importación, edición ni activación. |
| Perfiles de modelo | Editar los perfiles permanentes, incluyendo prompt, origen y asignaciones. | Editar perfiles permanentes y temporales (prompt y vencimiento solo en los temporales) y sus asignaciones. |
| Agentes | Editar el Coordinador y ver la configuración efectiva de los subagentes temporales en el centro de actividad. | Editar el agente principal y los subagentes (nombre, prompt, modelo, vueltas máximas y si puede delegar); borrar subagentes con sus ejecuciones y automatizaciones. |
| Automatizaciones | — | Crear, aprobar, pausar, reanudar y borrar schedules y hooks. |
| Proyectos | — | Registrar y quitar carpetas de trabajo ([protocolo](#proyectos-y-trabajos-de-terminal)). |

Instalar, habilitar y asignar son acciones distintas. Incluso con una asignación vigente, cada llamada se valida contra las políticas de la app y los permisos del usuario. Los subagentes reciben solo las capacidades necesarias para la subtarea, dentro del alcance autorizado para la tarea principal y para la delegación. Los perfiles temporales no instalan conectores, no agregan permisos y no eligen herramientas ajenas al catálogo elegible. Si cambia la definición de una herramienta, revisar el cambio antes de volver a autorizarla. Revocar o desactivar bloquea nuevas llamadas, incluso en ejecuciones ya iniciadas.

## Proyectos y trabajos de terminal

La persona registra **proyectos**: carpetas de trabajo con nombre único (sin distinguir mayúsculas, de hasta 60 caracteres) y ruta absoluta canónica que debe existir. Quitar un proyecto borra sus trabajos; la carpeta no se toca. El orquestador recibe la lista de proyectos en su prompt.

Un **trabajo de terminal** lanza dentro de la carpeta de un proyecto una herramienta externa de una lista cerrada, en su modo no interactivo: Codex (`exec`), Claude Code (`-p`) u OpenCode (`run`). El ejecutable se busca en el `PATH` y se lanza directo, sin intérprete de comandos: el pedido viaja como un único argumento y nunca lo interpreta una shell. La salida combinada se guarda a medida que llega, pero solo la cola (20 000 caracteres). Claude se lanza con `--setting-sources user --strict-mcp-config` y el pedido detrás de `--`: no ejecuta hooks ni servidores MCP del repositorio, y tampoco lee su `CLAUDE.md` ni el resto de `.claude/` (ni los MCP propios de la persona). OpenCode (2.x) se lanza con `run --standalone --` y `OPENCODE_DISABLE_PROJECT_CONFIG=1`: no carga MCP, plugins ni `AGENTS.md` del repositorio. Codex ignora esa configuración en carpetas no confiadas.

| Quién lo inicia | Qué ocurre |
|---|---|
| La persona (`start_cli`) | Pasa a la cola y arranca sin aprobación previa. |
| Un agente (`run_cli`) | Queda pendiente hasta que la persona lo aprueba (`approve_cli`); sin aprobar no arranca. |

- Estados: `pending`, `queued`, `running`, `completed`, `failed` y `cancelled`. Termina en `completed` solo con código de salida 0; si el ejecutable no está en el `PATH` o no se puede lanzar, falla con una nota en la salida.
- Límites: 6 trabajos vivos a la vez y pedidos de hasta 8 000 caracteres. Un trabajo en curso que lleva 300 segundos sin salida se marca una sola vez como detenido (`stalled`); la salida nueva levanta el aviso.
- `cancel_cli` detiene un trabajo en curso y mata también a sus procesos hijos; sobre uno pendiente equivale a rechazarlo.
- Al cerrar sin cancelarse dispara el hook `cli_finished` o `cli_failed`, con el pedido y la cola de la salida; el aviso de inactividad dispara `cli_stalled`.
- `project_status` es de solo lectura: resume `git status`, los archivos modificados en los últimos 15 minutos (sin recorrer dependencias ni artefactos), los procesos de las herramientas que están corriendo y los trabajos vivos del proyecto.
- Tras un cierre inesperado, los trabajos en cola o en curso pasan a `failed`; los pendientes siguen esperando a la persona.

En **Ajustes → Proyectos** se registra una carpeta (ruta absoluta y nombre, que se sugiere a partir de la ruta) y se quita con confirmación. En la vista de **Actividad** se lanza un trabajo eligiendo proyecto y herramienta, y se aprueba, rechaza o cancela cada uno; el contador del panel suma los trabajos vivos a las ejecuciones vivas. Son las acciones `add_project`, `remove_project`, `start_cli`, `approve_cli` y `cancel_cli` del comando de orquestación, que devuelve los proyectos y los últimos 30 trabajos en la misma vista. Estas herramientas corren con los permisos de la persona y todavía sin aislamiento; ver [Seguridad](SECURITY_MODEL.md#estado-de-la-integracion-de-agentes-externos).

## Interfaces e implementación

- Persistencia: `ProfileRepository` y `CatalogRepository` guardan perfiles, ítems del catálogo y asignaciones; `SqliteRepository` (`sqlite/orchestration.rs`, `sqlite/skills.rs`) guarda agentes, ejecuciones, pasos, disparadores y skills.
- Ejecución: `TaskExecutor` es la interfaz del ejecutor de tareas (simulador y revisión con modelo); `AgentExecutor` (`boetos-provider`) es la del adaptador de revisión dividida. El motor que conversa con el proveedor, interpreta las acciones y aplica topes y disparos es `Orchestrator` (`src-tauri/src/orchestrator.rs`).
- Catálogo y herramientas: MCP es una fuente de herramientas, no un mecanismo de autorización. La ejecución pasa por `ToolGateway`, la pasarela SQLite, que valida perfil, asignación y habilitación antes de enviar argumentos.
- En la revisión dividida, cancelar el intento descarta la llamada activa e impide publicar resultados tardíos. **Estado actual:** en la orquestación, cancelar una ejecución no cancela las que delegó.

## Adaptador interno de revisión

En una revisión dividida, el usuario confirma el destino y los grupos del manifiesto antes de iniciar la tarea. El host consume el plan una sola vez. `SupervisedReviews` identifica cada subtarea por tarea, intento e índice de grupo (desde cero). La configuración del proveedor y la versión del prompt quedan fijadas en el plan y registradas en el intento.

Cada llamada lleva un único grupo inmutable y el adaptador comprueba su identidad contra el plan confirmado. Incluso otro plan preparado con el mismo texto carece de esa autorización. La reparación conserva el grupo. El modelo recibe texto delimitado y no tiene acceso al sistema de archivos, comandos ni herramientas. Las rutas del diff son datos. La política de rutas para agentes con herramientas requiere además aislamiento físico antes de habilitar ese tipo de acceso.

Se ejecuta una subtarea por vez. El host rechaza planes de más de 32 grupos antes de enviar datos. Para N grupos hay como máximo N llamadas iniciales, una reparación compartida y una consolidación. Rigen los límites de contexto y salida del proveedor, 120 segundos por despacho delegado y el límite total del intento (300 segundos por defecto). Cancelar el intento descarta la llamada activa e impide publicar resultados tardíos. El proveedor remoto puede haber procesado datos ya enviados.

El coordinador valida cada respuesta y solo usa referencias citadas y verificadas al consolidar. Si la consolidación no entra en contexto, conserva las revisiones por grupo. El resultado exitoso incluye `validation.subtasks` con los índices, resúmenes y referencias autorizadas y citadas. Las revisiones de un solo grupo siguen el recorrido directo. Los adaptadores de cuentas externas y la elección de perfiles distintos por subtarea siguen pendientes.

## Calidad de las respuestas delegadas

Se aplican los principios de [Calidad y evaluaciones](QUALITY_AND_EVALS.md):

- Las propuestas del Coordinador (plan, perfil temporal, subtareas) y los resultados de subagentes que alimentan otra etapa usan salida estructurada con esquema versionado; el núcleo los valida antes de actuar. **Estado actual:** las acciones sí se validan contra la lista cerrada; los resultados de subagentes son texto libre, recortados, sin esquema ni validación.
- Los resultados citan las fuentes recibidas mediante identificadores verificables; la consolidación conserva esas referencias y no confirma afirmaciones sin respaldo.
- El Coordinador pide aclaración cuando el objetivo es ambiguo o falta información decisiva, en lugar de suponer.
- Cada tipo de tarea delegable tiene un golden set propio, que debe superar antes de habilitarse y en cada cambio de perfil, prompt o modelo.
- La delegación emite etapas observables (`planning`, `delegating`, `waiting_for_tool`, `consolidating`) que alimentan el avatar y el centro de actividad según [Movimiento](MOTION.md). **Estado actual:** solo la revisión dividida emite `planning`, `delegating` y `consolidating`; la orquestación registra pasos y avisa solo al panel.

```mermaid
sequenceDiagram
  actor U as Usuario
  participant C as Coordinador
  participant R as Runtime Rust
  participant S as Subagente
  U->>C: Solicitud
  C->>R: Propone subtarea y perfil existente, permanente nuevo o temporal
  R->>R: Valida alcance y fija configuración
  R->>S: Inicia con prompt, skills y herramientas autorizadas
  S->>R: Solicita herramienta
  R->>R: Verifica permiso vigente antes de llamar
  S-->>R: Entrega resultado
  R-->>C: Resultado y estado de la subtarea
  C-->>U: Resultado consolidado
```

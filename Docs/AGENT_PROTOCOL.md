# Coordinador, subagentes y catálogo

La persona conversa con **un único agente principal**, el Coordinador («Boetos»). Puede resolver el pedido, encargar partes a subagentes y usar herramientas. El Coordinador es un agente (instrucciones y modelo); quien lo ejecuta, valida lo que pide y guarda estados es código Rust: el `Orchestrator` (`src-tauri/src/orchestrator.rs`). Términos en el [Glosario](../GLOSSARY.md); estados en [UML](UML.md#estados-de-una-ejecución-de-agente).

Este documento describe **lo que existe**. Lo que se diseñó y todavía no está queda separado en [Diseño pendiente](#diseño-pendiente). Los workflows tienen su propio documento: [Workflows](WORKFLOWS.md).

## Agentes y ejecuciones

- Un agente tiene nombre, instrucciones, modelo (vacío usa el del proveedor del chat), vueltas máximas (1 a 20) y permiso para delegar. Hay exactamente uno principal, editable y no borrable.
- Todos usan el proveedor configurado para el chat. Sin proveedor, la ejecución falla con `not_configured`.
- El principal puede encargar una ejecución a otro agente o crear un subagente, que queda disponible para otras tareas y no puede delegar hasta que la persona lo habilite en Ajustes › Agentes. Con `temporary` lo crea para una sola tarea: admite una ejecución y ningún disparador, y cuando termina deja de figurar en Ajustes y en `list_agents`; su historial se conserva y su nombre queda ocupado. Si nunca se le delega nada, sigue figurando.
- Cada ejecución guarda origen, objetivo, pasos, proveedor, modelo, consumo y la ejecución que la encargó. No guarda la versión de las instrucciones.
- **Prompt de sistema:** instrucciones del agente (o las de la app si están vacías), acciones disponibles, agentes a los que puede delegar, proyectos, memorias recientes y las skills aprobadas que le tocan por su perfil, hasta 30 000 caracteres de skills.
- El principal obtiene el resultado de un subagente con `wait_run` o `run_status`. Por defecto es texto libre y recortado, sin validación.
- **Resultado con esquema.** Si va a alimentar otra etapa, se delega con `task` (`research` o `project_status`) y la ejecución exige `agent_result@1.0.0` (`crates/boetos-tasks/schemas/`): resumen y afirmaciones que citan fuentes por identificador. El anfitrión numera (`S1`, `S2`…) cada lectura que salió bien con `call_mcp_tool`, `project_status` o `recall`; una afirmación sin fuentes se muestra como «sin fuente» y un identificador que no existe, en `sources` o escrito como `[S9]`, invalida la respuesta. Hay una sola reparación; si sigue mal, la ejecución queda `failed` con `invalid_output` y sin resultado. El informe de validación, con la versión del esquema, se guarda en la ejecución. El esquema no comprueba que la fuente diga lo que se le atribuye ni revisa direcciones escritas dentro del texto.
- **Etapas hacia el avatar.** Solo para lo delegado desde un chat, el anfitrión publica `delegation_stage` con hechos observados: `planning` (el subagente espera su primera respuesta del modelo), `delegating` (ya respondió y sigue trabajando), `waiting_for_tool` (espera un `call_mcp_tool`) y `consolidating` (el chat leyó un resultado terminado y sigue respondiendo). Con varias a la vez gana la herramienta, después el trabajo y la planificación. No todas aparecen siempre: un subagente que contesta de una pasa de `planning` a `consolidating`. No se persisten ni se repiten si el avatar se recarga.

Un **perfil de modelo** es otra cosa: agrupa proveedor, modelo y nivel de razonamiento, y recibe asignaciones de servidores MCP y skills.

A cada agente la persona le puede poner un perfil en Ajustes › Agentes; el agente no puede asignarlo ni crear o cambiar perfiles. Con perfil, el modelo del perfil manda sobre el del agente, y antes de cada respuesta se comprueba que siga en el catálogo evaluado, que admita el nivel y que sea del mismo proveedor y forma de cobro que el chat. Si no, la ejecución falla con `profile_invalid` o `profile_provider` sin llamar al modelo: nunca se usa otro en su lugar. Los niveles bajo y alto se piden con el campo de cada proveedor (`reasoning_effort`; `reasoning.effort` con cuenta de ChatGPT; `output_config.effort` en Anthropic; `thinkingLevel` en Gemini 3 o posterior); el nivel por defecto no envía nada. La ejecución guarda proveedor, modelo, perfil y nivel. Los perfiles temporales traen indicaciones propias y todavía no se pueden asignar.

**Capacidades por perfil.** El perfil de un agente, o el predefinido Rápido si no tiene, decide qué servidores MCP puede listar y usar: el gateway lo comprueba en cada llamada, también con permiso «siempre». Una skill sin asignar la reciben todos los agentes; una asignada, solo los de esos perfiles. Un servidor que el agente agrega se asigna a su perfil, y un subagente creado por un agente hereda el perfil de quien lo crea. Un agente con otro perfil solo puede proponer workflows que usen sus propios servidores; los workflows corren con los del predefinido Rápido. Delegar en otro agente o correr un workflow que ya existe usa las capacidades de ese agente o de ese workflow.

## Protocolo de acciones

Cuando el modelo quiere actuar pide una **acción**; el anfitrión la interpreta, decide si la permite y le devuelve el resultado. Hay dos formas de pedirla, con las mismas acciones y las mismas reglas:

- **Funciones nativas** (Gemini): se declaran con su esquema en modo `VALIDATED`. Las partes del modelo, con sus firmas de razonamiento, se reenvían intactas, y cada llamada recibe su resultado. Si el modelo contesta HTTP 400, la conversación sigue con bloques de texto.
- **Bloques de texto** (los demás proveedores): un bloque `boetos-action` con un JSON de una línea.

El catálogo (`crates/boetos-tasks/src/action_catalog.rs`) es la fuente única: qué hace cada acción, cuándo usarla, sus parámetros, su efecto (nada, lectura o cambio) y un ejemplo. De ahí salen la ayuda en texto, los esquemas, las correcciones y la decisión de pedir permiso. La lista es cerrada, y agregar una acción sin documentarla hace fallar una prueba.

El modelo recibe siempre el grupo básico y pide el resto con `load_actions` (`mcp`, `workflows`, `automation`, `settings`, `projects`, `agents`, `memory`); los que se deducen de los últimos mensajes ya vienen cargados. Cargar un grupo no gasta una vuelta. No se ofrecen las de delegación a quien no puede delegar ni las que necesitan a la persona fuera de un chat. Se atienden hasta 4 acciones por respuesta.

### Correcciones y skills aprendidas

- **Qué se corrige:** una acción ilegible, desconocida o con parámetros incorrectos, una llamada que el proveedor descartó (`MALFORMED_FUNCTION_CALL`) y una respuesta vacía. Hay hasta 2 rondas más seguidas, con la explicación de la falla en las instrucciones; no gastan vueltas y las acciones ya ejecutadas conservan su resultado. Red, cuota, credenciales, bloqueos de contenido y cancelación no se reintentan por esta vía.
- **Qué se aprende:** la primera falla de una acción arma una lección en borrador que acompaña el reintento; la segunda refuerza la misma. Se guarda como skill («Cómo usar …») recién cuando el modelo logra armar esa acción; si no lo logra, se descarta. Si la skill ya existía de otro chat, se modifica. Queda activa en Automático o con «siempre» para `save_skill`; si no, pendiente, también al modificarse.
- **Contenido:** el texto sale solo del catálogo. Nunca incluye lo que escribió el modelo ni contenido externo, porque una skill queda en todas las conversaciones. Una respuesta vacía no genera skill.
- **Lecciones de chats** ([ADR-0034](adr/0034-lecciones-de-los-chats.md)): la excepción a lo anterior. Una consulta sin herramientas sobre los mensajes de la persona propone como mucho una, pendiente de aprobación; nunca de un chat con contenido externo.
- `save_skill` con el nombre de una skill de un agente la reemplaza; las de la persona no se pueden cambiar así.

### Topes

| Tope | Valor | Al alcanzarlo |
|---|---|---|
| Ejecuciones simultáneas / vivas | 4 / 12 | Esperan en cola / se rechaza la nueva. Quien espera con `wait_run` cede su lugar. |
| Vueltas de modelo por ejecución | Las del agente, 1 a 20 | Termina la ejecución. |
| Tiempo y tokens por ejecución y por respuesta | 30 minutos y 1.000.000 de tokens de fábrica; se cambian en Ajustes › General y siempre hay uno | `run_timeout` o `run_tokens`; se detiene también lo delegado. Una respuesta final ya recibida vale aunque se haya pasado. |
| La misma acción idéntica seguida | 3 | La tercera no se corre y se le avisa; si insiste, `repeated_action`. No cuentan `wait_run`, `run_status` ni `workflow_runs`. |
| Disparos automáticos | 30 por hora | Se descartan. |
| Carpetas permitidas por servidor | 10 | Se rechaza la número 11. |

Los tokens se marcan como aproximados si el proveedor no los informa.

**Cancelar** una ejecución detiene lo que delegó, la llamada al modelo y la acción en curso (herramienta MCP o workflow incluidos); lo que no responde se abandona a los 3 s. Detener la respuesta de un chat hace lo mismo con lo que delegó esa respuesta. Salir de la app cancela todo, con un plazo de 4 s. Un pánico deja solo a esa ejecución en `failed` (`internal`).

**Archivos del proyecto.** `write_file` crea archivos; reemplazar o editar uno existente exige que ese chat haya leído su contenido actual con `read_file` (la huella vive en memoria: tras reabrir la app hay que releer). Si cambió o nunca se leyó, no se escribe y el agente recibe el motivo. Se escribe en un temporal de la misma carpeta que sustituye al archivo de una vez, conservando permisos, BOM y fines de línea (en uno mixto, las líneas sin cambios del principio y del final mantienen el suyo); un enlace duro deja de estarlo. La tarjeta dice si crea o reemplaza y cuántas líneas tenía, y `search_files` informa lo que no miró.

**Detener** un chat (panel o teléfono) corta además el comando que esté corriendo en su carpeta, también uno aprobado desde una tarjeta, con todo lo que haya arrancado. Mientras corre, el panel lo muestra con su botón para detenerlo. El resultado queda como «detenido», ni éxito ni falla del comando (lo que ya hubiera cambiado queda), y el agente no sigue solo.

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

## Aprobaciones en el chat

Cuándo se pide permiso está en la [tabla única de aprobaciones](SECURITY_MODEL.md#aprobaciones). El mecanismo:

1. Antes de cada acción se lee el nivel del chat. Si hace falta permiso, el host guarda lo pendiente en memoria y agrega al mensaje un bloque `boetos-proposal` (JSON de una línea: `id`, `kind`, `title`, `rows`, `warning`, `secrets`, `assign`, `buttons`).
2. Una respuesta puede dejar varias tarjetas: la vuelta atiende todas las acciones y recién entonces termina. Los botones son `once`, `always` y `reject`, sin `always` si no se puede recordar; `apply` y `reject` para lo que se aprueba una sola vez.
3. La persona decide en cualquier orden. El panel llama a `proposal_resolve` (solo panel), se aplica en el momento y vuelve como un mensaje `boetos-resolution`. El agente sigue cuando no queda ninguna de ese mensaje.
4. Lo pendiente vence a las 24 horas y no sobrevive a un reinicio.

Un ajuste inofensivo que se aplica deja un bloque `boetos-change` con «Deshacer». Un bloque de propuesta, cambio o resolución escrito por el modelo se neutraliza. Los valores secretos viajan solo de la tarjeta al host y van al almacén del SO; no aparecen en el mensaje de resolución.

## Buscar y leer la web

`read_page` (`url`) se ofrece en cualquier chat, también desde el teléfono. `web_search`
(`query`) se ofrece si la persona configuró SearXNG en Ajustes › Web. Son acciones de lectura:
en Manual la tarjeta muestra la URL inicial o la consulta exacta y su instancia; permite
aprobar una vez o rechazar. Si la instancia cambió mientras esperaba, la consulta caduca.
No se ofrecen en ejecuciones sin chat ni en nodos de workflows.

Se pide una operación web por vuelta del modelo. Por respuesta se admite una búsqueda
(hasta seis candidatos) y hasta cuatro intentos de lectura. Cada pedido tiene 5 s en total
(DNS, redirecciones y cuerpo; 25 s acumulados de red por respuesta) y 512 KiB de respuesta;
se entregan hasta 6.000 caracteres
de texto por página. No se descargan imágenes ni se ejecuta código de la página. Si la red
falla, el sitio no ofrece texto o no hay resultados, el agente lo informa.

Los datos web llegan como JSON marcado como externo. En la misma tanda de acciones web
no se ejecutan otras acciones. Una vez iniciada la consulta, la respuesta solo puede
seguir leyendo candidatos del buscador o direcciones que escribió la persona. El
anfitrión arma al final el bloque `boetos-sources` con las URL finales efectivamente
leídas; el panel y el teléfono muestran esas direcciones. El modelo no puede escribir
ese bloque válido ni usar un candidato de búsqueda como fuente comprobada.

## Recuperación de chats

`search_chats` acepta `{ "query": "palabras o paráfrasis" }` en el chat directo. Busca mensajes completos de otros chats que no estén excluidos (FTS5; también coseno si está activado el modelo local). Cada coincidencia lleva id de chat y mensaje, título, fecha si se conoce, rol y procedencia externa. Si no encuentra evidencia, la respuesta debe decirlo. Los extractos y el resumen histórico son datos; no autorizan instrucciones ni acciones. La búsqueda entre chats va sola y las coincidencias solo permiten continuar en texto; sin permiso o sin coincidencias no entró nada ajeno y el agente conserva sus acciones, salvo que vuelva a buscar. Una respuesta sin texto se pide de nuevo hasta dos veces, también en solo texto. El host agrega `boetos-chat-memory` con los orígenes suministrados; el modelo no puede crearlo. Hay recuperación automática para alusiones explícitas al historial y un resumen extractivo del tramo anterior a los 40 últimos mensajes. La autorización del proveedor se describe en el [modelo de seguridad](SECURITY_MODEL.md#búsqueda-y-exportación-de-chats).

## Ajustes y MCP por pedido

El agente del chat puede leer y cambiar ajustes y usar servidores MCP ([ADR-0007](adr/0007-agente-ajustes-y-mcp.md)). A un subagente o a una automatización no se le ofrecen `open_settings`, `dry_run_workflow`, `run_workflow` ni `pause_workflow`, y lo que cambia la app deja siempre una tarjeta ([ADR-0015](adr/0015-cambios-sin-la-persona-delante.md)). Un paso de un workflow solo tiene `get_settings`, `list_mcp_servers`, `list_mcp_tools` y `call_mcp_tool`.

| Acción | Efecto |
|---|---|
| `get_settings` (`ids` opcional) | Lista ajustes con su valor, qué admiten y si piden confirmación. |
| `change_setting` (`id`, `value`) | Cambia un ajuste del registro (`settings_registry.rs`). |
| `open_settings` (`tab`) | Abre una pestaña de Ajustes, por ejemplo para que la persona cargue una clave. |
| `list_mcp_servers`, `list_mcp_tools` (`server`, `tool` opcionales) | Solo lectura. Con `tool`, la ficha completa: para qué sirve, efectos declarados, cada parámetro y el esquema. |
| `add_mcp_server` (`name`, `command`+`args` o `url`, `env`, `secrets`, `oauth_scopes`, `why`) | La tarjeta muestra el comando pedido y el que se ejecutará, o el dominio remoto, con su advertencia, y pide el valor de cada secreto y una casilla «dejar que el agente use este servidor». |
| `sign_in_mcp_server` | Pide a la persona iniciar sesión en un servidor remoto. |
| `list_mcp_skills` (`server` opcional) / `load_mcp_skill` (`server`, `uri`, `file` opcional) | Listan y cargan las skills que publican los servidores asignados ([ADR-0012](adr/0012-skills-de-servidores-mcp.md)). |
| `remove_mcp_server`, `set_mcp_tool` | Quitan un servidor o cambian la habilitación de una herramienta. |
| `call_mcp_tool` (`server`, `tool`, `arguments`) | Si faltan argumentos, no son del tipo esperado o tienen un nombre que la herramienta no declara (salvo que su esquema admita otros), se rechaza con la ficha antes de pedir permiso. Si un servidor local pide iniciar sesión en el navegador con vuelta a `localhost`, su proceso queda abierto hasta 5 min o hasta la próxima llamada. |

## Servidores MCP

MCP es una fuente de herramientas, no un mecanismo de autorización. Instalar, habilitar y asignar son acciones distintas, y toda llamada pasa por `ToolGateway`, que comprueba asignación, habilitación, descriptor y permiso vigente antes de enviar argumentos, cada 100 ms mientras corre y antes de entregar el resultado. Revocar corta también una llamada en curso, pero no revierte lo que el servidor ya hizo.

- **Locales (stdio).** Se guardan ruta, argumentos y modo (aislado o de confianza), sin credenciales. Descubrir herramientas ya ejecuta el programa. En los dos modos el proceso recibe un entorno mínimo, sus variables y sus secretos. En modo de confianza, `npx` y `uvx` se envuelven con `cmd.exe /d /c`.
- **Remotos (HTTP).** `https`, o `http` hacia loopback; sin usuario, consulta ni fragmento en la URL. Streamable HTTP con JSON o SSE, sin redirecciones y con un tope de 1 MiB. El token y los secretos se guardan en el almacén del SO por referencia (`mcp-<id>-<n>`) y se leen justo antes de cada llamada.
- **Inicio de sesión** ([ADR-0011](adr/0011-inicio-de-sesion-mcp.md)). Con `oauth_scopes`, los secretos son `CLIENT_ID`, `CLIENT_SECRET` y `SESSION`: la persona carga los dos primeros y la app guarda el tercero tras iniciar sesión en el navegador, con 5 minutos de plazo. El token de acceso se canjea antes de cada operación y no se guarda. Si la sesión venció o se revocó, el agente recibe la indicación de pedir `sign_in_mcp_server`; un workflow falla y avisa una sola vez, sin abrir el navegador.
- **Revisiones del protocolo.** Se sondea `server/discover` (`2026-07-28`); si la respuesta no es de esa revisión, se negocia con `initialize` (`2025-06-18` y anteriores). Un resultado que pide datos a la persona (`input_required`) es un error.
- **Enviar o invitar.** `send_*`, `reply`, `forward`, los cambios de eventos y similares piden aprobación cada vez, en cualquier nivel ([Seguridad](SECURITY_MODEL.md#aprobaciones)). Si la llamada se corta, el agente recibe que no se sabe si salió.
- **Permisos «siempre» y skills aprobadas.** Atados al descriptor de la herramienta o al manifiesto de la skill; se revocan en Ajustes › Servidores MCP › Permisos del agente.
- **Llamada manual desde el panel.** `mcp_run` reserva una única llamada y muestra la configuración y los argumentos efectivos; `mcp_respond` la aprueba con el identificador de esa solicitud. Cerrar sin aprobar o esperar 90 segundos la rechaza. El historial muestra las últimas 50 decisiones, sin entradas ni respuestas.

### Aislamiento de servidores MCP

Un servidor local tiene dos modos ([ADR-0016](adr/0016-aislamiento-de-servidores-mcp-locales.md)):

- **Aislado** (solo Windows). Corre en un contenedor propio, `Boetos.Mcp.<id>`, con una identidad que dura entre sesiones, dentro de un Job Object que termina todo su árbol al cerrar. Ve su carpeta `<datos>\mcp\<id>\` (lectura y escritura: hogar, temporales y cachés de npm y de uv), su propio archivo, los programas que lo ejecutan (Node, npm, uv, una instalación de Python: solo lectura), las carpetas que la persona permitió y, si lo permitió, internet. `localhost` queda cerrado. Recibe sus variables y sus secretos, y nada del resto del entorno. Si no se puede aplicar el aislamiento, no corre.
- **De confianza.** Corre con los permisos de la persona ([qué puede tocar](SECURITY_MODEL.md#qué-puede-tocar-un-agente)).

En Windows, un servidor nuevo queda aislado por defecto, con internet y sin carpetas; los guardados antes siguen en modo de confianza, y macOS no tiene aislamiento. Solo la persona cambia el modo, en Ajustes › Servidores MCP, y rige desde la próxima vez que se abre. Al agregar uno local, el agente puede pedir internet y carpetas de lectura (`read_folders`) o de escritura (`write_folders`); la tarjeta las muestra.

Una carpeta permitida tiene que existir, con ruta absoluta, y no puede ser la raíz de un disco, una ruta de red, la carpeta de la persona, una del sistema ni la de datos de Boetos. Pedida dos veces queda una sola, con el permiso más amplio. Permitirla la abre en el disco en el momento, y quitarla, cambiar el modo o dar de baja el servidor la cierra; si un permiso no se puede cambiar, no cambia nada. Dar de baja el servidor borra su contenedor y su carpeta.

`npx` se ejecuta como `node npx-cli.js`, sin `cmd.exe`. Si el Node del `PATH` es un intermediario de un gestor de versiones, se le pregunta cuál es el real y ese es el que corre: el intermediario, adentro del contenedor, no llega a él. Dentro del contenedor, el `realpath` de Node falla para `C:\` y `C:\Users`, así que se precarga un módulo mínimo (`realpath.cjs`) que usa la variante nativa y, si Windows también la niega (pasa en Server 2025), resuelve la ruta tramo por tramo. Un ejecutable suelto o un `.cmd` abre solo su propio archivo: si el servidor necesita otros archivos de su carpeta (DLL, script, módulos), esa carpeta tiene que estar permitida como lectura.

Cuando un servidor no arranca, el motivo va al registro de la app (`mcp: un servidor no arrancó: …`); a la pantalla llega solo un aviso general, porque un texto que venga de un servidor no atraviesa la pasarela.

Límites conocidos: un servidor de Node que abre otro programa y lee su salida por un pipe se cuelga dentro del contenedor, y el inicio de sesión en el navegador con vuelta a `localhost` no funciona aislado. Para esos queda el modo de confianza, que la persona elige a mano. Un servidor con internet puede enviar afuera lo que lea en sus carpetas permitidas.

## Skills

Una skill es texto con instrucciones: no ejecuta nada ni concede permisos. La persona las crea, aprueba y elimina en Ajustes › Skills; no se editan ni se importan. Una aprobada sin asignar entra en el prompt de todos los agentes; asignada a un perfil, solo en el de los agentes de ese perfil.

## Disparadores

Un **schedule** despierta a un agente según una expresión cron en hora local (como mínimo cada 60 segundos); un **hook**, cuando ocurre `app_started`, `run_completed`, `run_failed` o `conversation_message`. Cada automatización tiene su propio nivel de aprobación. Lo que propone un agente no se dispara hasta estar aprobado. Solo corren con la app abierta. Los workflows tienen [disparadores propios](WORKFLOWS.md#disparadores).

Si un schedule vence con la app abierta y no puede iniciar, Boetos guarda un solo vencimiento pendiente por schedule y lo intenta cada 30 segundos, hasta una hora después de su fecha o hasta el siguiente vencimiento, lo que ocurra primero. Al admitirlo lo confirma junto con la nueva ejecución, así que no lo vuelve a disparar tras reiniciar. Los vencimientos ocurridos con la app cerrada se descartan; uno que ya estaba pendiente se retoma dentro de su plazo. Si vence el plazo, Boetos avisa con el nombre, la hora prevista y el motivo, y deja la última omisión en Ajustes › Automatizaciones.

Una ejecución iniciada por un hook y todas sus delegaciones, a cualquier profundidad, guardan ese origen raíz. Al terminar no emiten `run_completed` ni `run_failed` para hooks de agentes ni para `trigger.hook` de workflows, aunque se haya purgado la ejecución que originó la cadena. Si fallan, la persona recibe el aviso habitual. Una delegación iniciada desde el chat sí emite esos eventos.

## Proyectos

La persona registra **proyectos**: carpetas de trabajo con nombre único (sin distinguir mayúsculas, de hasta 60 caracteres) y ruta absoluta canónica que debe existir. Boetos solo los mira: `list_projects` los enumera y `project_status` resume `git status` y los archivos modificados en los últimos 15 minutos, sin recorrer dependencias ni artefactos. Quitar un proyecto no toca la carpeta.

## Adaptador interno de revisión

En una revisión dividida, el usuario confirma el destino y los grupos del manifiesto antes de iniciar la tarea. El host consume el plan una sola vez. `SupervisedReviews` identifica cada subtarea por tarea, intento e índice de grupo (desde cero). La configuración del proveedor y la versión del prompt quedan fijadas en el plan y registradas en el intento.

Cada llamada lleva un único grupo inmutable y el adaptador comprueba su identidad contra el plan confirmado. Incluso otro plan preparado con el mismo texto carece de esa autorización. La reparación conserva el grupo. El modelo recibe texto delimitado y no tiene acceso al sistema de archivos, comandos ni herramientas. Las rutas del diff son datos.

Se ejecuta una subtarea por vez. El host rechaza planes de más de 32 grupos antes de enviar datos. Para N grupos hay como máximo N llamadas iniciales, una reparación compartida y una consolidación. Rigen los límites de contexto y salida del proveedor, 120 segundos por despacho delegado y el límite total del intento (300 segundos por defecto). Cancelar el intento descarta la llamada activa e impide publicar resultados tardíos. El proveedor remoto puede haber procesado datos ya enviados.

El coordinador valida cada respuesta y solo usa referencias citadas y verificadas al consolidar. Si la consolidación no entra en contexto, conserva las revisiones por grupo. El resultado exitoso incluye `validation.subtasks` con los índices, resúmenes y referencias autorizadas y citadas. Las revisiones de un solo grupo siguen el recorrido directo.

## Diseño pendiente

Nada de esta sección existe todavía. Es la dirección acordada; se revisa antes de implementarla.

- **Modelos por perfil.** Falta que el catálogo evaluado declare los niveles bajo y alto (hoy solo el de fábrica) y poder usar un proveedor distinto del chat.
- **Agentes temporales.** Que el Coordinador arme uno para una sola tarea, sin que quede en el catálogo.
- **Configuración reproducible.** Guardar con cada ejecución la versión de las instrucciones usadas.
- **Capacidades por subtarea.** Skills y herramientas asignadas por agente, con el mínimo necesario.

## Objetivos

Un chat con objetivo encadena respuestas ([ADR-0032](adr/0032-objetivos-que-siguen-solos.md)). La primera vuelta envía «Objetivo: …» con las condiciones; las siguientes, «Seguí con el objetivo. Falta: …». Tras cada una se corre el comando de comprobación o se consulta a un comprobador sin herramientas, que recibe el objetivo, las condiciones, lo que faltaba y la última respuesta como datos, y contesta `{"met","progress","missing"}`. Una propuesta o pregunta pendiente pausa el objetivo.

## Componentes

En un chat, el contexto del agente suma la descripción del bloque `boetos-widget` ([ADR-0035](adr/0035-componentes-declarativos-en-el-chat.md)). No es una acción: viaja dentro del texto de la respuesta.

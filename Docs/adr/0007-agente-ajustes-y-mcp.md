# ADR-0007: El agente cambia ajustes y usa MCP con aprobación de la persona

- Estado: Aceptada; la regla de qué pide permiso y el vencimiento de una hora, reemplazados por [ADR-0013](0013-niveles-de-aprobacion.md)
- Se decide en: TK #48, #49, #50 y #51

## Contexto

Hasta ahora el agente del chat podía delegar, programar y preguntar, pero no tocar la configuración ni usar herramientas MCP: todo eso exigía que la persona recorriera Ajustes. Se quiere que diga «poné el modo oscuro», «agregá el servidor de git» o «revisá el estado del repo» y el agente lo haga, sin ampliar su alcance más allá de lo que la persona aprueba.

## Opciones

1. **Herramientas nativas del modelo (function calling).** Cambia el contrato con cada proveedor y no hay un lugar uniforme donde mostrar una aprobación.
2. **Acciones `boetos-action` más una tarjeta de aprobación en el chat** (decisión de la persona como mensaje propio).
3. **Dar al agente acceso directo a los comandos del panel.** Descartado: el modelo decidiría y ejecutaría sin una barrera.

## Decisión

Opción 2, con el mismo mecanismo de bloques cercados que `ask_user`:

- **Acciones nuevas**: `get_settings`, `change_setting`, `open_settings`, `list_mcp_servers`, `add_mcp_server`, `remove_mcp_server`, `set_mcp_tool`, `list_mcp_tools`, `call_mcp_tool`. Solo en un chat con la persona; un subagente o una automatización no cambia ajustes ni propone servidores.
- **Lo que necesita a la persona no se ejecuta: queda como propuesta.** El host guarda la propuesta en memoria (vence a la hora, no sobrevive a un reinicio), el mensaje lleva un bloque ```boetos-proposal``` y la vuelta termina. La persona decide en la tarjeta; el comando `proposal_resolve` (solo panel) aplica y el panel envía la decisión como un mensaje suyo con ```boetos-resolution```. El modelo no tiene forma de resolverla, y un bloque de propuesta, cambio o resolución escrito por el modelo se neutraliza.
- **Aprobación siempre, aunque la autonomía esté activa**: agregar o quitar un servidor MCP, habilitar o deshabilitar sus herramientas, cada llamada a una herramienta sin permiso «siempre», y los ajustes sensibles (`chat.kind`, `chat.model`, `chat.base_url`, `autostart`). Los ajustes inofensivos (idioma, tema, sonidos, movimiento reducido, tamaño del panel, voz, escucha) se aplican directo, con una nota ```boetos-change``` y botón «Deshacer».
- **Fuera de su alcance, siempre**: claves y credenciales, su propia autonomía, la retención y borrado del historial, y los perfiles y asignaciones MCP. La asignación del servidor al agente la hace la persona con una casilla en la tarjeta de aprobación.
- **Permiso por herramienta**: «una vez», «siempre» o «rechazar». «Siempre» queda atado al descriptor de la herramienta; si el servidor lo cambia deja de regir (se ve en Ajustes → MCP → Permisos del agente, donde se revoca). La pasarela revisa asignación, habilitación, descriptor y permiso al llamar y de nuevo cada 100 ms mientras corre.
- **Servidores remotos** (Streamable HTTP/SSE): solo `https` (o `http` hacia `127.0.0.1`/`[::1]`), sin usuario, consulta ni fragmento, sin redirecciones, respuesta acotada a 1 MiB. El token Bearer vive en el almacén del SO por referencia (`mcp-<id>-<n>`), se lee justo antes de cada llamada y no pasa por el modelo, SQLite ni el registro. Los secretos de un servidor local siguen el mismo camino (`secret_env`).
- **Ajustes de interfaz** que vivían solo en `localStorage` (sonidos, movimiento reducido, escucha, tamaño del panel) pasan a tener copia en el host (`ui-settings.json`) para que el agente los lea aun con el panel cerrado. El panel conserva `localStorage` como caché.

## Consecuencias

- El prompt del agente cambió (acciones nuevas): las evaluaciones grabadas se corren y la evaluación con proveedor real queda manual y facturable.
- Una propuesta que vence o se pierde tras un reinicio hay que pedirla de nuevo; es deliberado (no hay aprobaciones colgadas).
- OAuth para servidores MCP remotos queda **pendiente**: hoy solo token Bearer. Se evaluó y requiere descubrimiento de metadatos, registro dinámico de cliente y renovación de tokens, un cambio aparte.
- El servidor local sigue en modo de confianza (corre con los permisos de la persona, sin `McpStdio::isolated`): por eso la tarjeta muestra el comando exacto y su advertencia.
- Los servidores propuestos con `npx`/`uvx` en Windows son scripts `.cmd`: se lanzan con `cmd.exe /d /c` y se rechaza un argumento con operadores del intérprete, para que lo que se lee en la tarjeta sea lo que corre.

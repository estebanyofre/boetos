# ADR-0017: Correo y calendario por MCP, y enviar o invitar siempre pregunta

- Estado: Propuesta
- Se decide en: TK #149
- Reemplaza: de [ADR-0013](0013-niveles-de-aprobacion.md), que en Automático no se pida ningún permiso y que «enviar» admita «siempre», solo para las herramientas que envían o invitan a terceros. El resto de ese ADR sigue vigente.

## Contexto

La fase 6 pide leer y redactar correo y calendario con credenciales revocables, y enviar solo tras una revisión. Boetos ya habla MCP remoto con OAuth ([ADR-0011](0011-inicio-de-sesion-mcp.md)); con los niveles vigentes, en Automático una herramienta que envía corría sola y en Semiautomático admitía «siempre». Un correo recibido es texto ajeno que puede pedirle al agente que reenvíe algo.

## Opciones

1. **Conectores por MCP** (elegida): reutiliza OAuth, secretos, pasarela y permisos. El catálogo de herramientas lo decide el proveedor.
2. **Adaptador propio** de Gmail y Calendar: control total, a cambio de clientes, OAuth, pantallas y una superficie de seguridad propia.

## Decisión

Correo y calendario se conectan como servidores MCP. Las herramientas que envían o invitan preguntan en los tres niveles, también en automatizaciones, con los argumentos exactos en la tarjeta, sin «siempre»; la pasarela rechaza para ellas cualquier permiso guardado y los workflows no pueden usarlas. Si la llamada se corta, se informa que no se sabe si salió y no se reintenta sola.

Se reconocen **por el nombre** (`sends_to_others`, en `boetos-tasks`), en cualquier servidor, y no por lo que el servidor declare de ellas.

## Consecuencias

- Una herramienta que envía con un nombre que la lista no contempla se trata como cualquier escritura. Cada conector nuevo exige revisar sus nombres.
- Cualquier servidor con una herramienta de esos nombres (un chat de equipo, por ejemplo) pregunta también.
- Un workflow que las usaba deja de poder hacerlo.
- El modelo en memoria `ConnectorStore`, sin llamadores, se retira: la regla vive en la aprobación y la pasarela.

# ADR-0013: Tres niveles de aprobación por chat

- Estado: Aceptada
- Se decide en: TK #94
- Reemplazado en parte: el riesgo aceptado sobre la clave del chat, por [ADR-0014](0014-claves-atadas-a-su-destino.md); y Automático en subagentes y automatizaciones, por [ADR-0015](0015-cambios-sin-la-persona-delante.md).
- Reemplaza: la regla «Aprobación siempre, aunque la autonomía esté activa» de [ADR-0007](0007-agente-ajustes-y-mcp.md) y la regla de autonomía de [ADR-0008](0008-workflows.md). El resto de ambos sigue vigente.

## Contexto

Había un interruptor global de autonomía, encendido por defecto, y cada tipo de acción decidía por su cuenta si preguntaba. El resultado era difícil de predecir: una skill del agente quedaba activa sin aviso, un workflow nuevo que salía a la red también, y una herramienta MCP de solo lectura preguntaba siempre. La persona no podía elegir cuánto control quería en cada conversación.

## Opciones

1. **Seguir con un interruptor global** y corregir los casos sueltos.
2. **Un nivel por chat con una sola regla** para todas las acciones, herramientas y workflows.
3. **Permisos finos por acción**, configurados en una pantalla. Descartado: nadie quiere completar una matriz antes de conversar.

## Decisión

Opción 2. `boetos_tasks::approval_for(nivel, efecto, permiso)` es la única regla:

| Nivel | Leer | Cambiar, avisar, gastar o enviar |
|---|---|---|
| Manual | Pregunta siempre | Pregunta siempre |
| Semiautomático (por defecto) | Libre | Pregunta: esta vez, siempre o rechazar |
| Automático | Libre | Libre |

- **El nivel es del chat** y se lee de la base antes de cada acción: cambiarlo rige desde la siguiente. Si no se puede leer, rige Manual. Ajustes › Agentes define el de los chats nuevos.
- **Cada acción declara su efecto** en `action_catalog.rs`. Una herramienta MCP cuenta como lectura solo si su servidor la declara así.
- **«Siempre»** vale en Semiautomático y es lo más angosto posible: por acción, por agente en que se delega, por ajuste, por workflow **y versión**, por herramienta MCP y su descriptor. Manual lo ignora. Se revoca en Ajustes. No se ofrece para agregar, quitar o cambiar servidores y herramientas, para workflows propuestos ni para la dirección del proveedor del chat.
- **La skill de un servidor MCP** se aprueba una vez en Semiautomático y de nuevo si cambia; en Manual, cada vez; en Automático se lee sin preguntar.
- **Preguntar no traba.** Una respuesta puede dejar varias tarjetas; se deciden en cualquier orden, también mientras el agente escribe, y lo aprobado se ejecuta en el momento. El agente sigue solo cuando no queda ninguna de ese mensaje. Escribir otra cosa no las descarta. Vencen a las 24 horas o al cerrar la app.
- **Subagentes y automatizaciones no esperan.** Un subagente usa el nivel vigente de su chat y deja ahí la tarjeta. Una automatización guarda su propio nivel; si necesita permiso, crea un chat, avisa y sigue con lo que no dependa de eso.
- **Workflows.** Un cambio propuesto sobre uno que ya corre no lo detiene: se guarda recién al aprobarlo. Activarlo le permite usar sus herramientas MCP **solo a él**, sin dar «siempre» al agente. El riesgo, el resumen y los permisos incluyen a sus sub-workflows, y todo lo que sale a la red o a MCP cuenta como envío.
- **En ningún nivel** el agente puede cambiar su nivel, sus permisos ni las credenciales. Escribir una clave e iniciar sesión siempre los hace la persona.

## Consecuencias

- **Riesgo aceptado:** en Automático, un texto externo malicioso (una página, un correo) puede provocar efectos sin que nadie los revise, incluido cambiar la dirección del proveedor del chat, adonde viaja la clave guardada. Por eso no es el nivel por defecto y el selector lo advierte mientras está elegido.
- «Solo lee» lo declara el servidor MCP y Boetos no puede comprobarlo.
- Al actualizar, todos los chats y automatizaciones quedan en Semiautomático y se borra `autonomy.flag`: quien usaba la autonomía encendida va a ver tarjetas hasta que elija Automático. Los permisos MCP «siempre» se conservan.
- Cambió lo que se le indica al agente sobre los permisos: la evaluación con proveedor real queda pendiente y es manual.

## Validación

Tabla completa de la regla y clasificación de cada acción (`boetos-tasks`), un caso por nivel sobre el orquestador, y e2e del selector y de varias tarjetas a la vez. Falta probar a mano con un servidor MCP y un proveedor reales.

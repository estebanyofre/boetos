# ADR-0020: El teléfono decide tarjetas y usa los tres niveles

- Estado: Aceptada
- Se decide en: TK #166
- Reemplaza en parte a: [ADR-0018](0018-acceso-desde-el-celular.md)

## Contexto

ADR-0018 dejó al teléfono fuera de lo que tiene efectos: no escribía en chats en «Automático» y las tarjetas se decidían en la PC. La persona quiere usarlo como la PC: ver y cambiar el nivel de cada chat, elegir su proyecto y aprobar lo que pide el agente. Con [ADR-0019](0019-chats-de-proyecto.md), un chat de proyecto además puede escribir archivos y ejecutar comandos.

## Decisión

- El teléfono puede **crear chats y cambiar su nivel y su proyecto**. Un chat nuevo nace con el nivel de fábrica de la PC; si la persona lo pasa a «Automático», desde ahí el teléfono le escribe como la PC.
- Puede **decidir desde el teléfono** las tarjetas de acciones del agente y de llamadas a herramientas MCP: «Permitir una vez» o «Rechazar». Lo que pide claves, inicia sesión, agrega o cambia servidores MCP, cambia ajustes o queda «siempre» se sigue decidiendo en la PC.
- Lo que no cambió: el teléfono no ve ni toca claves, ajustes ni servidores MCP; sigue vinculándose por QR y bloqueándose con huella o PIN.

## Consecuencias

- Un teléfono vinculado y desbloqueado en manos ajenas puede aprobar acciones, y en «Automático» hacer que el agente escriba archivos y ejecute comandos en la carpeta de un proyecto. La llave autentica al aparato, no a la persona: el bloqueo del teléfono es el único freno, y se corta con «Olvidar este celular».
- El protocolo del teléfono cambia a `boetos/remote/2`: una app vieja no habla con una PC nueva, ni al revés.

## Validación

Pruebas de los dos extremos sobre loopback (crear, cambiar nivel y proyecto, decidir) y de qué tarjetas acepta la PC. Probado a mano por la persona el 29-12-2026 en su teléfono, con la lista de pruebas de la entrega: lista por proyectos, fichas de nivel y proyecto, tarjetas decididas desde el teléfono y barra de escritura única.

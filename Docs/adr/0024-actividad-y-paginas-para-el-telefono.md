# ADR-0024: El teléfono ve quién está respondiendo y lee por páginas

- Estado: Propuesta
- Se decide en: TK #193 y TK #194
- Amplía: [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)

## Contexto

Al volver a un chat, el teléfono no sabía si la PC seguía respondiendo. Además, el historial llegaba de una sola vez (hasta 1 MiB, con un tope de tiempo total que una mala señal no alcanzaba) y solo se veían 200 chats ordenados por creación.

## Decisión

- `Chats` informa qué chats tienen una respuesta en curso, también las empezadas en la PC, y `Messages` lo informa del chat leído. Detener ya era un pedido permitido.
- Los chats y los mensajes viajan por páginas, con un cursor que entrega la PC. Los chats se ordenan por actividad (migración 0027).
- Las lecturas se dan por muertas tras 6 s sin recibir bytes, no por su duración total.
- El teléfono sondea cada 3 s la vista abierta, solo en primer plano. No hay un canal de avisos ni texto en vivo al reconectar.
- El protocolo pasa a `boetos/remote/4`. La PC sigue aceptando las versiones 2 y 3 únicamente para contestar que la versión es incompatible.

## Consecuencias

- El APK y el escritorio se actualizan juntos; la vinculación se conserva.
- El teléfono puede recorrer todos los chats, no solo los primeros 200: es más lo que puede leer, no lo que puede hacer.
- El sondeo gasta algo de datos mientras la app está a la vista.
- Un mensaje que no entra en una trama no se muestra en el teléfono y se avisa.

# ADR-0040: Contactos entre personas

- Estado: Propuesta
- Se decide en: TK #214

## Contexto

Dos personas quieren que sus Boetos se manden mensajes y acuerden horarios. Abre la app a datos de
terceros, así que no puede reutilizar los permisos del teléfono, que es un aparato propio.

## Decisión

- Protocolo propio y mínimo sobre iroh, aparte del teléfono: otro ALPN (`boetos/contact/1`), otra
  llave y otro extremo. No A2A: exige un servidor HTTP alcanzable y describe capacidades de agentes
  que acá no se ofrecen.
- Vínculo con una invitación de un solo uso (10 min) y un código de 6 dígitos que **las dos**
  personas comparan y confirman. Cualquiera corta.
- Solo viajan textos y pedidos de horario (hasta 6 opciones). Cada contacto arranca sin permisos:
  «mandarme mensajes» y «proponerme horarios» se dan por separado. La respuesta a un pedido propio
  se acepta una sola vez.
- Todo envío lo aprueba la persona viendo el texto exacto. Si lo propone el agente
  (`message_contact`), hay tarjeta siempre, también en Automático, sin «siempre» y sin poder
  aprobarla desde el teléfono.
- Lo recibido **no llega al modelo** ni produce envíos: no hay bucles ni inyección posibles por
  este camino. El aviso no lleva el contenido.
- Tope de 20 mensajes por hora y contacto en cada sentido. Lo que no llega se reintenta cada minuto
  durante 7 días, por los relays públicos si hace falta.
- Lo conversado queda en `<datos>/contacts.json`, legible en Ajustes.

## Consecuencias

- Sin correo ni calendario (#149) los horarios los escribe la persona.
- El agente no lee las respuestas: si se quiere, la persona las copia al chat.
- `contacts.json` no está cifrado, como los chats.
- Con la red abierta, un tercero que conozca la llave pública solo logra que se le cierre la
  conexión.

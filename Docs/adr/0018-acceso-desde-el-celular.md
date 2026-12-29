# ADR-0018: Acceso desde el celular por iroh, con vinculación por QR

- Estado: Aceptada
- Se decide en: TK #159 a #161

## Contexto

La persona quiere usar el agente desde su teléfono Android. La PC está detrás de NAT, sin IP pública. El alcance acordado es personal: un usuario, con la PC encendida y Boetos abierto. Quien controle el teléfono le da órdenes a la PC, así que el canal tiene que admitir solo aparatos vinculados por la persona.

## Opciones

1. **iroh** dentro de las dos apps: conexión directa con hole punching y relay cifrado si no se puede.
2. **Tailscale:** maduro, pero obliga a instalar otra app y tener cuenta en ambos aparatos.
3. **Servidor propio** de retransmisión: control total, con costo y mantenimiento.

## Decisión

Opción 1, con los relays y el directorio públicos de n0.

- El agente sigue en la PC. Claves, archivos y base no se copian al teléfono.
- Cada aparato genera su par de llaves Ed25519. La privada no sale del aparato; en la PC queda en el almacén de credenciales del SO.
- **Vinculación:** la PC muestra un QR con su llave pública, su relay y direcciones, y un permiso de un solo uso que vale 2 minutos. Las dos pantallas muestran el mismo código de 6 dígitos, derivado de ambas llaves y del permiso, y la persona lo confirma en la PC. No hay certificados ni autoridad: el aval es el QR más la confirmación.
- Una llave no vinculada no puede pedir nada. Olvidar un aparato corta sus conexiones.
- **Apagado de fábrica.** Sin activarlo no se abre ninguna conexión.
- **Lista cerrada de pedidos:** listar chats, leer mensajes, enviar y cancelar. Claves, ajustes, servidores MCP y aprobaciones no tienen pedido.
- **Un chat en «Automático» no admite mensajes desde el celular.** Con el teléfono robado, esos mensajes ejecutarían acciones sin que nadie las apruebe. Las tarjetas que aparezcan se deciden en la PC.

El crate `boetos-remote` implementa los dos extremos y no depende de Tauri.

## Consecuencias

- Los relays públicos tienen límite de tráfico y no garantizan servicio. Alcanza para una persona; para terceros habría que usar relays propios o pagos.
- El directorio público de n0 asocia la llave pública de la PC con su relay, para encontrarla cuando cambia de red. El relay ve direcciones IP y volumen, no el contenido.
- Un desconocido que conozca la llave pública de la PC puede llegar a abrir una conexión cifrada; se cierra sin leer pedidos, salvo mientras hay un QR a la vista.
- Un programa que corra con los permisos de la persona (un servidor MCP en modo de confianza) puede leer la llave y editar la lista de aparatos. No le da nada que ya no tenga en la PC, pero sí una vía para volver desde afuera.
- Las llaves autentican aparatos, no personas: el bloqueo del teléfono es responsabilidad de la app (TK #163).
- Cambiar de PC o de usuario del SO obliga a vincular de nuevo.

## Validación

Pruebas con dos extremos reales en loopback (vinculación, rechazo, QR gastado, llave desconocida, olvido y respuesta que termina sin el teléfono). Probado a mano por la persona (TK #163) en un Motorola Edge 60 Fusion con datos móviles, detrás de NAT real: vincular, chatear, cambiar de red y reconectar tras reiniciar la PC. Lo que este ADR restringía sobre «Automático» y las tarjetas lo reemplaza [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md).

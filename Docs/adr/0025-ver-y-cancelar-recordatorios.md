# ADR-0025: Ver y cancelar recordatorios desde el panel y el teléfono

- Estado: Propuesta
- Se decide en: TK #199
- Amplía: [ADR-0022](0022-recordatorios-con-alarma-en-el-telefono.md)

## Contexto

Los recordatorios solo se veían preguntándole al agente, se marcaban como sonados antes de avisar y los muy atrasados desaparecían sin rastro. ADR-0022 decidió que el teléfono no tuviera un pedido para escribirlos.

## Decisión

El pedido de lectura del teléfono incluye también los perdidos, marcados como tales, y se suma **un** pedido de escritura: quitar un recordatorio por número (cancelar un pendiente o descartar un perdido). No pasa por una tarjeta de aprobación: es un toque de la persona, no una acción del agente. La PC comprueba que el aparato esté vinculado. Crear sigue siendo cosa del agente.

La PC anota la reserva antes de mostrar el aviso y lo da por avisado después. Si no se pudo mostrar, o la app se cerró en el medio, o pasó más de un día, queda como **perdido**: se prefiere que no suene a que suene dos veces.

No sube el número del protocolo: es un pedido nuevo y un campo opcional.

## Consecuencias

- Un teléfono vinculado puede borrar recordatorios pendientes.
- Una app anterior sigue funcionando y no programa los perdidos, que ya pasaron. Una app nueva contra una PC anterior lista, pero no puede quitar.
- Un recordatorio cortado justo después de mostrarse figura como perdido aunque se haya visto.

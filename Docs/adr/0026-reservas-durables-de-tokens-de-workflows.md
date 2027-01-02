# ADR-0026: Reservas durables de tokens para llamadas de workflows

- Estado: Propuesta
- Se decide en: TK #203

## Contexto

El motor retenía un cerrojo durante toda la llamada al modelo. Eso impedía
aprovechar los workflows paralelos y solo comprobaba el consumo de entrada
después de que el proveedor ya había recibido el pedido. Un corte después del
envío también podía hacer desaparecer el consumo.

## Decisión

Un semáforo limita las llamadas simultáneas de todos los workflows. La espera
por un permiso cuenta para el plazo del run; el plazo del nodo empieza al
obtenerlo. SQLite autoriza dentro de una transacción corta: compara el
presupuesto del run (compartido por ramas y sub-workflows) y el diario del
workflow raíz, y registra la reserva antes de permitir el envío. Ningún bloqueo
de la base permanece durante la red. La ventana móvil de 24 horas se mide
desde cada admisión, incluso si el run había empezado antes de una pausa larga.
Para el consumo de versiones anteriores se conserva la fecha del run.

La reserva contempla entrada y salida: el host aporta una cota de entrada y
manda al proveedor el máximo de salida que cabe en el saldo. Las respuestas
con uso confirmado devuelven lo que sobró y las que no lo informan se estiman
por bytes; un pedido rechazado localmente lo devuelve todo. Si pudo llegar al
proveedor y falló, se cobra la reserva completa. Esto incluye una caída del
proceso: no hay una reserva efímera que se pierda al reiniciar.

Mientras otra llamada del mismo workflow tiene saldo apartado, una nueva solo se
admite si entra con toda la salida que pide; si no, espera a que la otra
devuelva lo que no usó. Sin `max_tokens` pide todo el saldo, así que esas se
atienden de a una, como antes. Entre workflows distintos no hay espera.

La sesión de ChatGPT no admite un máximo de salida. Se la trata como una llamada
sin `max_tokens` y se cobra lo que informe, aunque pase la reserva: el run falla
y el consumo queda anotado.

## Consecuencias

- Se descartan las reservas solo en memoria: perderlas al cerrar permitiría
  volver a gastar tokens de pedidos sin respuesta.
- Los límites dependen de que el proveedor respete el máximo de salida y de que
  su tokenización de entrada esté cubierta por la cota del host. Para las API de
  texto se reservan los bytes más un margen para la plantilla de chat. Una
  respuesta que excede la reserva se rechaza; el cliente no puede deshacer el
  consumo externo.
- **Con ChatGPT el presupuesto no es estricto:** puede pasarse en la salida de
  una llamada, igual que antes de este cambio. Se decidió así para que `llm.call`
  siga funcionando con esa cuenta.
- Un fallo de red puede consumir todo el cupo reservado, aunque el proveedor
  haya usado menos.

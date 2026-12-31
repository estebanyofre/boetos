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
con uso confirmado devuelven lo que sobró; un pedido rechazado localmente lo
devuelve todo. Si pudo llegar al proveedor pero no se conoce el uso, se cobra
la reserva completa. Esto incluye una caída del proceso: no hay una reserva
efímera que se pierda al reiniciar.

## Consecuencias

- Se descartan las reservas solo en memoria: perderlas al cerrar permitiría
  volver a gastar tokens de pedidos sin respuesta.
- Los límites dependen de que el proveedor respete el máximo de salida y de
  que su tokenización de entrada esté cubierta por la cota del host. Para las
  API de texto se reservan los bytes más un margen para la plantilla de chat.
  Una respuesta que excede la reserva se rechaza; el cliente no puede deshacer
  el consumo externo ni dar garantías sobre un servidor compatible que ignore
  el límite. La sesión de ChatGPT no admite un máximo de salida y no puede
  ejecutar `llm.call`; las demás rutas de chat no cambian.
- Un fallo de red puede consumir todo el cupo reservado, aunque el proveedor
  haya usado menos. Si mientras tanto otro nodo no cabe, recibe un error de
  presupuesto; que haya un permiso del semáforo libre no le concede más tokens.

# ADR-0023: Reintentos de envío del teléfono sin mensajes duplicados

- Estado: Propuesta
- Se decide en: TK #192
- Amplía: [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)

## Contexto

La PC puede guardar un mensaje aunque se corte la conexión antes de que llegue `Accepted`. Evitar el doble toque o no repetir el pedido automáticamente no basta: la persona puede tocar «Enviar» otra vez porque la app conservó el texto. Comparar solo el texto o recargar el historial tampoco distingue dos mensajes iguales enviados a propósito de dos intentos del mismo envío.

## Decisión

El teléfono asigna un UUID a cada envío y conserva el mismo UUID si la persona reintenta el mismo texto sin confirmación. La PC deriva un id de mensaje del dispositivo y el UUID. En una transacción busca o guarda ese mensaje: si ya corresponde al mismo chat y texto, lo confirma y no vuelve a ejecutar al agente. Rechaza reutilizar el id para un mensaje distinto.

`Send` requiere el UUID desde `boetos/remote/3`. No se agrega como campo opcional: un host anterior podría ignorarlo y repetir la escritura. La creación del chat, con su nivel y proyecto, es atómica.

## Consecuencias

- Los dos extremos se actualizan juntos; conservan la vinculación. La base no necesita migración.
- Los borradores y los ids pendientes viven en memoria en el teléfono. Cambiar de chat o bloquear la app no los descarta; cerrar el proceso sí.
- Un reintento puede recibir `busy` mientras la respuesta original ocupa el chat; conserva su id para el siguiente intento.
- Las pruebas de estado simulan navegar durante la creación, un corte de red y el reintento. Una prueba contra SQLite comprueba que el mismo id inserta un único mensaje, incluso con pedidos concurrentes y después de reabrir la base.

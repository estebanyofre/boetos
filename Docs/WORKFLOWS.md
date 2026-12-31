# Workflows

Un workflow es un grafo acíclico de pasos con disparadores, entradas, permisos y versiones inmutables (`boetos.workflow/v1`). Corre sin gastar al agente en cada paso. El porqué del diseño está en [ADR-0008](adr/0008-workflows.md) y [ADR-0009](adr/0009-editor-visual-de-workflows.md); las reglas de seguridad, en [Seguridad](SECURITY_MODEL.md#workflows); los estados, en [UML](UML.md#estados-de-un-workflow); las tablas, en [DER](DER.md). Qué está verificado y qué falta: [Estado](IMPLEMENTATION_STATUS.md).

## Piezas

| Pieza | Dónde | Qué hace |
|---|---|---|
| Modelo y validador | `crates/boetos-workflows/src/` | Definición, rutas JSON exactas en los errores, ciclos, puertos, referencias entre nodos, permisos. |
| Catálogo de componentes | `catalog.rs` | Única lista de componentes, con esquema, permisos, riesgo y ejemplo. La búsqueda funciona en español e inglés. |
| Motor | `engine/` | Ejecución, reintentos, concurrencia, pausas, ensayos y recuperación. |
| Planificador | `engine/scheduler/` | Disparadores con tiempo, sondeos y topes. |
| Adaptadores | `boetos-tasks` (SQLite) y `src-tauri/src/workflow_ipc.rs` | Persistencia; avisos, voz, modelo y MCP. |
| Ventana | `src/workflows/`, `workflows_window.rs` | Lista, lienzo editable, trazas, permisos y JSON. |

## Disparadores

Solo se dispara un workflow `active`, y solo con la app abierta.

| Disparador | Comportamiento |
|---|---|
| `trigger.manual`, `trigger.agent` | Lo inicia la persona o el agente (`run_workflow`). |
| `trigger.schedule` | Cron en hora local. `catchup` decide qué hacer con lo perdido por apagado o suspensión: `skip`, `once` o `all`. |
| `trigger.interval` | Relativo al último run. |
| `trigger.poll` | Mide cada cierto tiempo y sigue solo si el resultado cambió (`changed`, `unique`, `greatest`); `for` pide que el cambio se sostenga. La primera medición solo fija la referencia. El cursor se confirma si el run terminó bien. |
| `trigger.hook` | Eventos de la app más `workflow_finished` y `workflow_failed`, sin ciclos. Los [hooks de agentes y sus delegaciones](AGENT_PROTOCOL.md#disparadores) no emiten `run_completed` ni `run_failed`. |
| `trigger.webhook` | `POST http://127.0.0.1:47821/w/<workflow>/<disparador>` con la cabecera `x-boetos-token`. Solo escucha en el equipo. El token se genera en la ventana y se muestra una sola vez; generar otro anula el anterior. |
| `trigger.file_watch` | Sondea cada segundo una ruta activa de `permissions.fs`; la primera foto solo fija la referencia. |

Los topes de disparos automáticos (por hora y simultáneos) son globales y se cambian en la ventana, junto con «Pausar todos». Son independientes de los schedules y hooks de agentes ([Disparadores de agentes](AGENT_PROTOCOL.md#disparadores)). Un workflow con disparador automático no puede declarar entradas obligatorias sin `default`.

Los disparadores de cron e intervalo reintentan cada 30 segundos si no hay cupo, si un límite del workflow impide admitirlos o si falla el almacenamiento. Cada disparador guarda como máximo un vencimiento pendiente; el plazo termina al pasar una hora o al llegar el próximo vencimiento, lo que ocurra primero. Para fechas recuperadas tras apagado o suspensión, el plazo empieza al observarlas y tampoco pasa del próximo vencimiento futuro. `catchup: all` admite hasta diez fechas seguidas mientras haya cupo; si una queda pendiente, no se encolan más fechas de esa tanda. Un pendiente ya observado sobrevive un reinicio; un vencimiento admitido se confirma al registrar el run, para que no se repita. Cuando se agota el plazo, la app avisa y la lista muestra la última omisión con su hora y motivo.

La carpeta vigilada recorre hasta 5.000 entradas por disparador (también cuenta directorios y archivos que no coinciden con el glob) fuera del runtime async. Si falla la lectura o se supera el tope, la app avisa y conserva la última foto completa; al recuperarse, compara con esa foto y solo informa cambios reales. Un error de lectura se vuelve a sondear con espera creciente, hasta un minuto entre intentos. Si no hay carpetas activas, el vigilante espera a que cambie una definición o su estado.

Tras agrupar repeticiones del mismo evento y archivo durante el debounce, cada cambio se conserva hasta que se registra su ejecución. Si no hay cupo, se reintenta con esperas crecientes, de un segundo a un minuto. Cada disparador admite hasta 256 cambios en espera: si se llena la cola, conserva los más antiguos y avisa cuántos descartó. Los avisos de lectura y descarte quedan como ejecuciones omitidas en el historial del workflow. La foto y la cola están en memoria: al reactivar una carpeta o reiniciar Boetos, la primera foto vuelve a fijar la referencia sin generar eventos.

## Ejecución

- **Efectos.** Cada intento con efectos se registra antes de hacerlo. Si la app se corta en el medio, el reintento queda bloqueado hasta que la persona revise qué pasó.
- **Reintentar.** Un run fallido, cancelado o interrumpido retoma desde el paso que falló y reutiliza lo confirmado, con la misma versión y las mismas entradas.
- **Ensayo en seco.** No llama al modelo, no avisa ni guarda estado. Se puede fijar la salida de un paso, correr hasta un paso o reejecutar desde uno.
- **Pausas** (`human.approve`, `human.form`, `human.choose`, `human.review_edit`). El run queda en `waiting_for_human` hasta la respuesta, en el panel o en la ventana, o hasta el vencimiento: 24 horas por defecto, 7 días como máximo. La espera no gasta el plazo del run ni un lugar simultáneo, y sobrevive a un reinicio.
- **Plantillas en parámetros.** Un texto con `{{` o `{%` se evalúa como plantilla.

## Pedírselos al agente

Solo el agente que responde en un chat puede proponer workflows. El catálogo no va en el prompt: el agente lo recorre.

1. `find_components` busca por palabras (sin consulta devuelve un núcleo; `{"category":"template"}` lista plantillas) y `describe_component` da la ficha.
2. `validate_workflow` devuelve errores con su ruta JSON.
3. `dry_run_workflow` ensaya sin efectos; `mocks` fija salidas. Si el workflow ya existe usa una copia temporal.
4. `propose_workflow` lo propone.

La tarjeta sale de la definición, nunca del modelo: disparadores, lecturas, escrituras, envíos, riesgo máximo, costo y permisos, con los de sus sub-workflows. Aprobarla lo deja `active`. Si ya hay uno corriendo, sigue igual hasta que la persona decide; mientras tanto, su ventana muestra entero el cambio propuesto y lo compara con la versión actual. Cuándo hace falta la tarjeta: [Aprobaciones](SECURITY_MODEL.md#aprobaciones). Completan `list_workflows`, `run_workflow`, `workflow_runs` y `pause_workflow`.

Activar un workflow le permite usar las herramientas de `permissions.mcp`, suyas y de sus sub-workflows, **solo a él**: no le da «siempre» al agente. Si alguna no está habilitada, no se activa.

## La ventana

Una sola instancia, creada al abrirla por primera vez desde el panel, la bandeja o la tarjeta del agente. Cerrarla la oculta y recuerda tamaño y posición.

- **Editar.** Paleta con la misma búsqueda del agente (Ctrl+K), conexiones que rechazan ciclos y puertos inválidos, formularios generados desde el esquema de cada componente, validación en vivo, deshacer, notas, agrupar en sub-workflow y vista de pasos para teclado y lector de pantalla. La selección es una sola: lo resaltado es lo que muestra el inspector y lo que se copia o borra. Lo elegido se mueve arrastrando o con las flechas. El JSON escrito y sin aplicar cuenta como cambio pendiente: se aplica al guardar, al salir de esa vista o antes de cualquier otro cambio, y si no se puede leer se explica el motivo. Abrir otro workflow, también desde el chat, pregunta qué hacer con lo pendiente.
- **Guardar** crea una versión en borrador; ampliar permisos pide confirmación. Las posiciones y notas no cuentan como contenido.
- **Trazas.** Elegir un run dibuja el camino recorrido y muestra entrada, salida, error e intentos de cada paso. Los secretos reconocibles por nombre se tapan en la entrada; las salidas no se tapan.

## Límites conocidos

`llm.call` admite hasta cuatro llamadas simultáneas globales por defecto
(`EngineLimits::max_parallel_llm`). El cupo no consume el plazo del nodo, pero
sí el del run. Cada llamada reserva entrada y salida antes de enviar; los
topes del run y de las últimas 24 horas del workflow incluyen lo reservado
por otras llamadas; una que no entra completa mientras otra del mismo workflow
tiene saldo apartado espera a que termine. Con la sesión de ChatGPT, que no admite
tope de salida, cada llamada aparta todo el saldo, corre sola y puede pasarse en lo
que dure su respuesta. Si el proveedor contesta sin datos de consumo se estima por
bytes; si falla tras el envío, se cobra la reserva completa. Véanse el [ADR de reservas](adr/0026-reservas-durables-de-tokens-de-workflows.md)
y las [mediciones de rendimiento](PERFORMANCE.md#tk-203-tareas-chat-y-workflows).

- `flow.join` con `mode: any` espera a que terminen todas las ramas.
- `flow.wait_for_event` vive en memoria: un reinicio interrumpe el run.
- El contador de disparos por hora vuelve a cero al reiniciar.
- Un sondeo cuyo run esperaba a la persona durante un reinicio puede volver a preguntar.

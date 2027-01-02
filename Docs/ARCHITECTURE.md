# Arquitectura

**Decisión inicial:** monolito modular Rust, hexagonal ligero, Tauri 2 y Svelte/TypeScript. La elección del renderer sigue en propuesta ([ADR-0001](adr/0001-shell-de-escritorio.md)): Slint es alternativa si el WebView impide cumplir los presupuestos medidos.

```mermaid
flowchart LR
  Avatar["Svelte: ventana avatar"] --> Shell["Tauri: IPC, bandeja, atajo y ventanas"]
  Panel["Svelte: ventana panel"] --> Shell
  Tray["Bandeja del SO"] --> Shell
  Phone["App Android (mobile/)"] -->|"boetos-remote sobre iroh"| Shell
  Workflows["Svelte: ventana workflows"] --> Shell
  Shell --> App["Servicio de tareas (casos de uso Rust)"]
  Shell --> Orq["Orquestador: agentes y acciones"]
  Shell --> Motor["Motor de workflows"]
  Orq --> Ports
  Motor --> Ports
  Orq --> Tools["ToolGateway: servidores MCP"]
  Motor --> Tools
  App --> Domain["Dominio: tareas, intentos y etapas"]
  App --> Quality["Preparación de entrada y validación de salida"]
  App --> Ports["Puertos: repositorios, ejecución e infraestructura"]
  Adapters["Adaptadores: proveedor, SQLite, credenciales"] --> Ports
  App --> Events["Eventos de actividad"]
  Events --> Shell
  Shell --> Avatar
  Shell --> Panel
  Shell --> Workflows
```

## Estructura

La raíz del repo es a la vez el proyecto npm y el workspace Cargo; no hay un paquete `apps/desktop` ni un crate único de dominio.

```text
Cargo.toml, Cargo.lock              # Workspace en la raíz (src-tauri y seis crates) y perfil release (LTO, un solo codegen)
rust-toolchain.toml, .node-version  # Toolchains fijados: Rust 1.100.0 con clippy y rustfmt; Node 24.21.0
package.json, vite.config.ts        # Proyecto npm en la raíz: entradas avatar.html, panel.html y workflows.html (más splash.html)
src/
  avatar/                           # Ventana del avatar: máscara de impacto, gesto y hover
  panel/                            # Ventana del panel: conversación, actividad y ajustes por pestañas (con la galería)
  workflows/                        # Ventana de workflows (ADR-0009): lista, lienzo (@xyflow/svelte + elkjs), pasos, JSON y trazas
  shared/
    avatar/                         # Robot por capas en SVG, catálogo de animaciones y proyección de estados
    theme/                          # Temas de personaje: paleta, carácter del sonido y dibujo SVG de un tema
    task-ipc/, workflow-ipc/, ipc.generated.ts  # Tipos generados desde Rust (no editar a mano)
    locales/                        # Textos en español (es) e inglés (en), incluidas las poses del avatar y la Galería
                                    # Iconos de línea, botones, markdown, tokens de movimiento, i18n y registro
src-tauri/                          # Shell: composición, IPC por área, ventanas, bandeja, gesto y funciones del SO
  src/native/                       # Adaptadores por SO (windows.rs, macos.rs)
  src/bin/export_ipc.rs             # Genera el contrato TypeScript del shell
  src/orchestrator.rs               # Motor de los agentes: vueltas, ejecuciones y topes
  src/orchestrator/                 # Aprobaciones, disparadores, ejecución de acciones y pruebas del motor
  src/agent_host.rs, desktop_host.rs # Puerto del agente y tarjetas de propuestas del escritorio
  src/desktop_host/                 # Ajustes, MCP y workflows pedidos por el agente
  src/settings_registry.rs, ui_settings.rs # Registro y persistencia de ajustes (ADR-0007)
  src/remote_ipc.rs                 # Acceso desde el celular: encenderlo, vincular y atender los pedidos sobre chats
  src/themes.rs, theme_ipc.rs       # Temas de personaje: lectura, validación del SVG y administración desde el panel
  themes/                           # Temas integrados (empaquetados en el binario)
  capabilities/                     # Permisos de cada ventana (avatar, panel, workflows)
crates/
  boetos-tasks/                     # Tareas, conversaciones, perfiles, catálogo MCP y skills, orquestación
    migrations/                     # Migraciones SQLite versionadas
    src/sqlite/                     # Adaptador SQLite (escritor único)
    src/mcp/                        # Transportes de servidores MCP: stdio (aislado en Windows o de confianza), HTTP remoto y carpetas permitidas
    src/projects.rs, project_watch.rs   # Proyectos: carpetas registradas; project_files.rs obra dentro de ellas desde sus chats
    src/bin/export-types.rs         # Genera los tipos TypeScript de tareas
  boetos-review/                    # Calidad: preparación del diff, validación, evals y benches (código puro)
  boetos-provider/                  # Proveedores de modelos, prompts, streaming, respuestas grabadas y evaluaciones
  boetos-voice/                     # Voz: reconocimiento (STT) y síntesis (TTS) detrás de traits y un registro de motores; sin Tauri ni SQLite
  boetos-remote/                    # Acceso desde el celular: protocolo, vinculación y túnel iroh, lado PC y lado teléfono; sin Tauri (ADR-0018)
  boetos-workflows/                 # Workflows: modelo, validación y catálogo puros; módulo engine/ asíncrono sobre Tokio (ADR-0008)
    src/bin/export-types.rs         # Genera los tipos TypeScript de workflows
mobile/                             # App Android: proyecto Tauri aparte sobre el cliente de boetos-remote (mobile/README.md)
tests/e2e/                          # Humo de frontend (Edge headless) y flujo nativo
scripts/                            # Medición y pruebas locales por script
Docs/                               # Especificación, ADR y registros de medición (la evidencia gráfica es local)
.agents/skills/, skills-lock.json   # Skills para agentes de código: no son código del producto
```

Las reglas del dominio (`domain.rs` y los puertos de `repository.rs`) no importan Tauri, Tokio ni SQLite. `service.rs` orquesta los casos de uso sobre Tokio, y los adaptadores de cada crate (`sqlite.rs`, `mcp.rs`, `executor.rs`, `tools.rs`) son los únicos que dependen de SQLite, de procesos del sistema o de la API del SO. La aplicación decide cuándo persistir y emitir; los adaptadores satisfacen las interfaces (`trait` de Rust) definidas por los casos de uso. El punto de composición en `src-tauri` elige e inyecta los adaptadores al arrancar. Tauri expone comandos específicos y el WebView no tiene red propia (la CSP solo permite IPC) ni una terminal. Los procesos que lanza la app son los servidores MCP locales que la persona registró, aislados en Windows o en modo de confianza ([Seguridad](SECURITY_MODEL.md#qué-puede-tocar-un-agente)), y consultas o utilidades fijas, como `git status` en un proyecto o el motor de voz local; ninguno de esos pasa por un intérprete de comandos, salvo `npx` y `uvx` en modo de confianza, que Windows corre con `cmd.exe`. Aparte, en un chat de proyecto el agente ejecuta comandos en PowerShell (`sh` fuera de Windows), sujetos al nivel del chat ([ADR-0019](adr/0019-chats-de-proyecto.md)). El crate `boetos-review` es código puro y determinista: se prueba sin red ni proveedor.

## Teléfono

La app Android no ejecuta nada del agente: por `boetos-remote` pide a la PC listar, escribir y decidir, y `src-tauri/src/remote_ipc.rs` lo traduce a las mismas operaciones del panel (`ChatService` y `resolve_proposal`). Diagramas, pedidos permitidos y límites en [La app del teléfono](MOBILE.md).

## Piezas intercambiables

| Puerto | Adaptadores iniciales o previstos | Contrato que deben respetar |
|---|---|---|
| `TaskRepository` y `ActivityReader` (el servicio los consume juntos como `TaskStore`) | SQLite; memoria para pruebas | Cargar tarea e intentos, deduplicar creación, validar transiciones concurrentes y guardar estado, evento y resultado atómicamente; leer proyección y cursor consistentes. |
| `ConversationRepository`, `PreferencesRepository`, `FeedbackRepository` | SQLite; memoria para pruebas | Orden estable de mensajes y borrado según [DER](DER.md); preferencias con valores predeterminados compatibles con datos antiguos; una valoración por intento. Cuando borrar abarca conversaciones y tareas, usar una operación transaccional compartida. |
| `WorkflowStore` | SQLite (`boetos-tasks`, migración 0014); memoria para pruebas | Versiones inmutables con hash de contenido que excluye `ui`; guardar contenido distinto crea la versión siguiente y vuelve a `draft`; transiciones de estado solo por el ciclo `draft → approved → active ↔ paused`. Los errores de dominio se detectan antes de escribir. |
| `RunStore`, `NodeHost` | SQLite (`boetos-tasks`, migración 0015) y adaptador Tauri (`src-tauri/src/workflow_ipc.rs`); memoria y host falso en pruebas | El motor registra runs y pasos, limita la concurrencia y recupera runs al reiniciar. Pide avisos, voz, chat o modelo por el puerto `NodeHost`. Las credenciales solo pasan del almacén del SO al proveedor en el shell. |
| `ProfileRepository`, `CatalogRepository` | SQLite; memoria para pruebas | Perfiles permanentes y temporales; ítems del catálogo y sus asignaciones por perfil, con revocación inmediata. |
| `TaskExecutor` | Simulador; flujo con modelo (revisión directa o dividida) | Declarar capacidades, informar etapas observables y distinguir resultado, error clasificado, pérdida de sesión y cancelación confirmada. |
| `ModelProvider` | Revisión: cliente compatible con OpenAI (cubre OpenAI, compatibles y Ollama local) y reproductor de respuestas grabadas para pruebas. El chat del panel habla además con Gemini y Anthropic. | Declarar capacidades (salida estructurada, streaming, contexto máximo), destino local/remoto, uso de tokens y errores clasificados. La aplicación decide si puede enviar datos y qué proveedor asigna. |
| `CredentialStore` (estructura del shell, no un `trait`) | Credential Manager, Keychain; almacén efímero para pruebas | Guardar, renovar o eliminar credenciales por referencia opaca; sin secretos en UI ni en repositorios. Las sesiones oficiales de agentes se gestionan en el agente. |
| Puertos de voz y escritorio | Adaptadores nativos, locales o cloud cuando corresponda | Mantener contratos separados para captura, transcripción, síntesis, notificaciones y demás capacidades al incorporarlas. |

Los repositorios se definen por operaciones del dominio, no por tablas ni por un CRUD genérico: la aplicación pide una transición o un snapshot; no arma consultas SQL ni separa escrituras que deban ser atómicas. El [DER](DER.md) describe el adaptador SQLite, no la interfaz que deben copiar otros almacenes.

Usar perfiles explícitos: **producción** con SQLite y credenciales del SO, **demo** con ejecutor simulado y **pruebas** con memoria, ejecutor controlable y respuestas grabadas. Cambiar un proveedor mediante configuración afecta a las tareas nuevas; un intento activo conserva su adaptador y su configuración. Cambiar la infraestructura de persistencia requiere cerrar la ejecución activa y migrar explícitamente los datos que se quieran conservar. Sustituir el frontend requiere otro host que traduzca comandos y eventos al mismo núcleo; no modifica las reglas de tareas.

No hace falta cargar plugins ni introducir un contenedor de dependencias para intercambiar piezas. Inyectar adaptadores al componer la app y mantener el trabajo pesado bajo demanda. Las reglas puras del dominio pueden permanecer concretas; los puertos se aplican donde entra o sale información o se produce un efecto externo.

## Flujo de una tarea de resumen

Detalle de formato, validación y métricas en [Calidad y evaluaciones](QUALITY_AND_EVALS.md).

```mermaid
flowchart LR
  A["preparing_input<br/>filtrar, numerar F/H, presupuestar"] --> B["sending"]
  B --> C["streaming<br/>borrador visible"]
  C --> D["verifying<br/>esquema, referencias, idioma"]
  D -->|válido| E["completed<br/>resultado confirmado"]
  D -->|inválido| R["repairing<br/>un único reintento"]
  R --> D
  D -->|sigue inválido| F["failed: invalid_output<br/>o resultado con advertencias"]
```

1. **Preparación:** Rust filtra el diff según reglas visibles, asigna identificadores estables a archivos (`F1`) y hunks (`F1:H2`), estima tokens y decide si cabe en una llamada o si resume por archivo y consolida (map-reduce). Lo omitido queda registrado.
2. **Llamada:** prompt versionado; la entrada viaja delimitada como datos no confiables. Se pide salida estructurada conforme a un JSON Schema cuando el proveedor lo admite.
3. **Streaming:** el texto parcial se muestra como borrador; no es resultado.
4. **Validación:** el validador determinista comprueba esquema, que cada referencia exista en el manifiesto enviado, idioma y límites. Las referencias se traducen a ruta y líneas en Rust; el modelo nunca produce rutas.
5. **Reparación:** si la validación falla, un único reintento con la lista de errores. Si persiste, se descartan las referencias inválidas y se marca el resultado con advertencias, o falla con `invalid_output` si el resumen no es utilizable. Nunca se confirma una referencia no verificada.
6. **Confirmación:** resultado, informe de validación y transición a `completed` en la misma transacción.

## Etapas

El estado del intento rige las transiciones; la **etapa** describe qué ocurre dentro de `running` y alimenta al avatar y al panel. El contrato define ocho etapas: `preparing_input`, `sending`, `streaming`, `verifying` y `repairing` en el recorrido directo, y `planning`, `delegating` y `consolidating` en la revisión dividida ([UML](UML.md#etapas-dentro-de-running)). En las tareas solo el servicio de tareas emite etapas, a partir de hechos observados; lo delegado desde un chat tiene las suyas, efímeras, que publica el orquestador ([protocolo](AGENT_PROTOCOL.md)). Un cambio de etapa se persiste como evento con su mensaje localizable; no admite porcentajes. `waiting_for_tool` y `waiting_for_approval` no son etapas de tarea: la orquestación registra esos momentos como pasos de ejecución ([Coordinador, subagentes y catálogo](AGENT_PROTOCOL.md)).

## Ejecución, cancelación y recuperación

- El MVP ejecuta una tarea a la vez con un flujo fijo. `start_task(request_id, input)` registra tarea e intento atómicamente, devuelve sus IDs y ejecuta en segundo plano. Un mismo `request_id` con la misma entrada devuelve la tarea existente; con otra entrada se rechaza.
- Comandos de tareas: `start_task`, `retry_task`, `cancel_task`, `get_task`, `get_activity`, `subscribe_stream`, `unsubscribe_stream`; los flujos del host y dónde está la lista de comandos, en [src-tauri/README.md](../src-tauri/README.md). Cerrar ventanas no cancela el trabajo. Salir de la app inicia el apagado del runtime.
- Una transición o cambio de etapa persistido genera un evento con secuencia global, versión de contrato, `task_id`, `attempt_id`, estado y etapa. Estado y evento se escriben en una transacción; se publica después del commit. El flujo parcial de texto es efímero y no es un resultado final. Borrar o purgar una tarea publica `task_deleted`, una lápida por tarea.
- El cliente se suscribe antes de pedir un snapshot. Guarda los eventos recibidos mientras carga; aplica los posteriores al cursor del snapshot en orden y solicita otro snapshot si detecta un salto. SQLite es la fuente de verdad.
- Cancelar mueve el intento a `cancelling` y solicita detener la ejecución. Solo una confirmación permite `cancelled`; si no llega dentro del límite de cancelación, queda `interrupted`. Una actualización condicionada al estado vigente resuelve la carrera entre resultado y cancelación: gana la primera transición válida persistida; si ganó `cancelling`, no se admite `completed`.
- El host es de instancia única. Al arrancar, marca los intentos activos de la sesión anterior como `interrupted`. Reintentar requiere una acción explícita y crea un intento distinto; un adaptador solo puede entregar resultados para el intento que inició.

### Límites de tiempo

Valores iniciales configurables, a ajustar con mediciones:

| Límite | Valor inicial | Al vencer |
|---|---|---|
| Confirmación de cancelación | 10 s | `cancelling → interrupted` |
| Sin datos del proveedor (inactividad del stream) | 30 s | `failed: provider_timeout` |
| Duración total de un intento de resumen | 5 min | Persistir `failed: attempt_timeout` y luego solicitar detener al ejecutor; un resultado tardío se descarta. Válido en el MVP porque el modelo no produce efectos externos. |

### Errores clasificados

| Código | Causa | Acción ofrecida |
|---|---|---|
| `auth_required` | Credencial ausente, inválida o vencida | Abrir ajustes del proveedor |
| `usage_limited` | Límite de uso o rate limit | Reintentar más tarde; mostrar espera si el proveedor la informa |
| `provider_timeout` / `provider_unavailable` | Red o servicio | Reintentar |
| `context_exceeded` | La entrada no cabe ni dividida | Reducir selección |
| `content_rejected` | El proveedor rechazó el contenido | Revisar selección o cambiar proveedor |
| `invalid_output` | La salida no superó validación tras reparar | Regenerar; reportar caso |
| `attempt_timeout` | Límite total superado | Reintentar o reducir selección |

Ningún error dispara reintentos automáticos de efectos externos; solo se reintentan la reparación de formato descrita arriba y, en el chat, las [acciones mal armadas](AGENT_PROTOCOL.md#correcciones-y-skills-aprendidas).

### Errores del chat

El chat no usa los códigos de revisión de arriba: un fallo del proveedor en la conversación llega a la UI con un código `chat_*` que no menciona diffs ni revisiones (los de autenticación, límite de uso, `timeout` y configuración se comparten). `boetos-provider` observa el stream (`ChatDiagnostic`: estado HTTP, eventos leídos, motivo de cierre, motivo de bloqueo, código de error dentro del stream, partes que no son texto, función que falló) y lo usa para clasificar; `chat_failure` (`src-tauri/src/chat_ipc.rs`) lo traduce.

| Código | Causa | Qué ve la persona |
|---|---|---|
| `chat_empty_reply` | El modelo no escribió nada, tampoco en los 2 intentos extra (el último, sin acciones) | Reintentar, decir dónde están los datos o cambiar de modelo |
| `chat_tool_call` | El modelo armó mal una acción (p. ej. `MALFORMED_FUNCTION_CALL`, haya o no texto antes) y no la corrigió en 3 intentos | Pedirlo en partes más chicas o cambiar de modelo |
| `run_timeout` / `run_tokens` | Pasó el tiempo o los tokens máximos de Ajustes › General; también se detiene lo que delegó | Subir el tope o achicar el pedido |
| `repeated_action` | Pidió tres veces seguidas la misma acción, se le avisó e insistió. Esperar o consultar algo en curso no cuenta | Pedirlo de otra forma |
| `chat_blocked` | Bloqueo de contenido informado por el proveedor (`SAFETY`, `blockReason`…) | Reformular o cambiar de modelo |
| `chat_unreadable` | Evento que no es JSON, evento > 256 KiB o respuesta > 1 MiB | Detalle en el registro |
| `chat_unavailable` / `chat_context` | Proveedor caído, saturado o con un error dentro del stream que no sea un límite de uso / contexto excedido | Reintentar / conversación nueva |

El motivo exacto (p. ej. `finish=SAFETY`) queda en el registro y, según dónde falló, como «Detalle técnico» bajo el error del chat (último fragmento de `chat_reply` o `chat_repeat`, no se guarda) o como paso `note` de la ejecución (línea `orquestación: el modelo falló (…)`). Solo contiene códigos del protocolo saneados a `[A-Za-z0-9_-]`, nunca texto de la conversación, claves ni cuerpos remotos.

El chat guarda el texto visible al detenerse o fallar, incluso un mensaje vacío si todavía no llegó texto. Conserva las tarjetas de propuesta y Deshacer ya emitidas; un Detener tardío no sustituye un resultado confirmado. El historial enviado toma la versión completa más reciente de cada respuesta anterior o, si ninguna se completó, la última parcial con una marca de incompleto y sus bloques neutralizados. Un parcial no se lee por voz ni es resultado de una automatización.

`chat_repeat` usa la misma reserva que `chat_reply`. Exige el id de la última versión de la última pregunta (o el de la pregunta si ningún intento guardó mensaje). Reusar la pregunta no dispara el evento de mensaje nuevo, y cambiar de versión en el panel solo cambia lo que se muestra. Sin efectos previos, el modelo recibe el contexto y las acciones habituales. Si cualquier intento de esa pregunta pudo actuar, el panel pide confirmación y el modelo recibe el mismo contexto del agente, el registro de efectos y ninguna acción. El anfitrión deja constancia antes de despachar un efecto; si aún no hay confirmación, se trata como posible. Una propuesta por sí sola no cuenta, salvo que crearla ya haya cambiado algo. Una herramienta MCP cuya lectura está sin verificar se trata como efecto posible.

## IPC, ventanas y rendimiento

Presupuestos y protocolo de medición en [Rendimiento](PERFORMANCE.md).

- **Contrato tipado:** los comandos, eventos y DTO se definen en Rust, en `src-tauri/src/contract.rs`, y sus tipos TypeScript se generan con `ts-rs` a `src/shared/ipc.generated.ts` (cómo regenerarlo y verificar el drift: [AGENTS.md](../AGENTS.md)). Los cambios aditivos hasta hoy no incrementaron `schema_version`, que sigue en 1 tanto en el shell como en tareas; un cambio incompatible para un cliente viejo debe incrementarla en ambos.
- **Streaming:** usar `tauri::ipc::Channel` por suscripción para el texto parcial, con fragmentos agrupados cada 16–50 ms. Los eventos de estado y etapa siguen el canal de actividad persistida.
- **Historial de chats:** el panel dibuja 25 conversaciones por página y pide los resultados de búsqueda por página al [índice local](DER.md). Al abrir un resultado de mensaje, limita el dibujo a una ventana alrededor de la coincidencia. Solo el panel tiene IPC para renombrar, buscar y escribir una exportación mediante el selector nativo ([Seguridad](SECURITY_MODEL.md#búsqueda-y-exportación-de-chats)).
- **Ventanas:** cada ventana tiene su propio bundle (Vite multi-page). El avatar no carga chat, markdown ni ajustes; las secciones secundarias del panel se cargan de forma diferida, y Mermaid (`src/shared/mermaid.ts`) solo se importa al aparecer el primer diagrama. El panel se crea al arrancar, salvo con `BOETOS_LAZY_PANEL=1`. La ventana de **workflows** (`workflows_window.rs`) es una cuarta ventana creada bajo demanda, una sola instancia: se abre desde el panel (`open_workflows`), la bandeja y la tarjeta de propuesta; cerrarla la oculta y guarda su geometría en `<datos>\workflows-window.json`. Su capability solo da los comandos de workflows, el tema y el registro; los comandos de workflows aceptan `panel` y `workflows`. El host avisa `workflow_changed` a ambas.
- **Foco y clics:** el avatar no se activa al mostrarse ni al pulsarlo (ventana no activable en Windows; `NSPanel` no activante en macOS, con una subclase propia en `src-tauri/src/native/macos.rs`). Las zonas transparentes dejan pasar los clics alternando `set_ignore_cursor_events` según una máscara de impacto: en Windows lo decide un sondeo del puntero a 30 Hz y en macOS se delega al compositor. La transparencia en macOS requiere `macOSPrivateApi`, lo que excluye la Mac App Store (ver [ADR-0001](adr/0001-shell-de-escritorio.md)).
- **Controlador de gesto del avatar:** el avatar envía `begin_gesture(punto_de_agarre)` al pulsar sobre la silueta. Desde ese momento el host, en un adaptador nativo por SO:
  - desactiva el click-through;
  - sigue la posición global del cursor sincronizado con el refresco del monitor y mueve la ventana;
  - aplica el umbral de 6 px y el temporizador de 500 ms;
  - detecta la suelta del botón y la tecla Escape mediante el estado global de entrada, porque la ventana no está activa;
  - emite `gesture_click`, `gesture_drag_started`, `gesture_hang_started`, `gesture_released` y `gesture_cancelled`;
  - envía al avatar, por un `Channel` abierto solo durante el gesto, la velocidad del cursor (máximo 60 muestras/s) para el balanceo de `held`, la inclinación de `dragged` y la detección de `dizzy` ([Catálogo de animaciones](ANIMATION_CATALOG.md#animaciones-de-interacción-tomar-y-soltar)).

  Al soltar, ajusta la posición al área útil del monitor y la guarda por monitor. El seguimiento solo corre durante el gesto; en reposo no hay hooks globales. La única actividad periódica es el sondeo de puntero de Windows, a 30 Hz mientras la app está abierta. No se usa `startDragging()` porque cede el movimiento al SO y el WebView deja de recibir la suelta. Reglas del gesto en [Movimiento](MOTION.md#interacción-directa).
- **Animación:** el host envía una señal explícita de visibilidad a cada ventana para pausar o reanudar; no depender solo de `visibilitychange`. El avatar se anima en SVG con CSS y Web Animations API ([ADR-0002](adr/0002-motor-de-animacion-del-avatar.md)).
- **Persistencia:** SQLite en modo WAL con un único hilo escritor que serializa transacciones y conexiones de lectura separadas ([ADR-0003](adr/0003-acceso-a-sqlite.md)).
- **Arranque:** proveedores, credenciales y secciones secundarias se inicializan bajo demanda. La actividad periódica es acotada y duerme el resto del tiempo: el sondeo de puntero del avatar en Windows (30 Hz, solo decide el click-through), el tick de 30 s de schedules y hooks de `agent_trigger`, y el tick de 30 s del planificador de workflows (solo lista workflows activos y no toca la base si nada vence). Todo lo demás reacciona a eventos.

## Evolución

### Suscripciones personales y API

Mantener dos modos explícitos: **API con clave propia** para proveedores de modelos, y **cuenta personal** de ChatGPT con su inicio de sesión oficial ([ADR-0010](adr/0010-cuenta-de-chatgpt.md)). Anthropic no permite lo mismo con Claude.ai, así que Claude se usa solo con API key.

Boetos no lee tokens de otras aplicaciones ni los copia a SQLite, y no lanza agentes externos (Codex, Claude Code, OpenCode): esa función se retiró en el TK #93. La [investigación de sus interfaces](registros/2026-12-21-interfaces-cli.md) queda como referencia histórica.

### Incorporación de módulos

Añadir otros proveedores cuando exista un segundo uso real y después de pasar la evaluación de calidad. Voz y modelos pesados se activan bajo demanda. El producto tiene un único Coordinador (agente), distinto del servicio de tareas (código), que puede reutilizar perfiles de subagentes o crear perfiles permanentes o temporales, con un catálogo compartido de herramientas y skills; ver [contratos de agentes](AGENT_PROTOCOL.md). MCP se reserva para herramientas. Evaluar Goose frente al flujo propio cuando existan necesidades de planificación y delegación comprobables; enriquecer el dominio antes de dividir el workspace en más crates.

## Voz en el panel

El panel lee las respuestas por frases mientras llegan (`voice.svelte.ts`) y, con auriculares, deja que la voz de la persona las corte ([ADR-0036](adr/0036-interrumpir-hablando.md)).

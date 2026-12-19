# Arquitectura

**Decisión inicial:** monolito modular Rust, hexagonal ligero, Tauri 2 y Svelte/TypeScript. Validar Tauri con el prototipo visual antes de elegir definitivamente el renderer ([ADR-0001](adr/0001-shell-de-escritorio.md)). Slint es alternativa si el WebView impide cumplir los presupuestos medidos.

```mermaid
flowchart LR
  Avatar["Svelte: ventana avatar"] --> Shell["Tauri: IPC, bandeja, atajo y ventanas"]
  Panel["Svelte: ventana panel"] --> Shell
  Tray["Bandeja del SO"] --> Shell
  Shell --> App["Servicio de tareas (casos de uso Rust)"]
  App --> Domain["Dominio: tareas, intentos y etapas"]
  App --> Quality["Preparación de entrada y validación de salida"]
  App --> Ports["Puertos: repositorios, ejecución e infraestructura"]
  Adapters["Adaptadores: proveedor, SQLite, credenciales"] --> Ports
  App --> Events["Eventos de actividad"]
  Events --> Shell
  Shell --> Avatar
  Shell --> Panel
```

## Estructura

La raíz del repo es a la vez el proyecto npm y el workspace Cargo; no hay un paquete `apps/desktop` ni un crate único de dominio.

```text
Cargo.toml, Cargo.lock          # Workspace en la raíz y perfil release (LTO, un solo codegen)
package.json, vite.config.ts    # Proyecto npm en la raíz: dos entradas, avatar.html y panel.html
src/
  avatar/                       # Arranque de la ventana del avatar
  panel/                        # Chat, actividad, revisión, ajustes por pestañas y galería del prototipo
  shared/                       # Lo que comparten ambas ventanas
    avatar/                     # Robot por capas en SVG, catálogo de animaciones y proyección de estados
    task-ipc/, ipc.generated.ts # Tipos generados desde Rust (no editar a mano)
    locales/                    # Textos en español (es) e inglés (en)
                                 # Iconos de línea, botones, markdown, tokens de movimiento, i18n y registro
src-tauri/                      # Shell: composición, IPC por área, ventanas, bandeja, gesto y funciones del SO
  src/native/                   # Adaptadores por SO (windows.rs, macos.rs)
  src/bin/export_ipc.rs         # Genera el contrato TypeScript
  capabilities/                 # Permisos de cada ventana (avatar, panel)
crates/
  boetos-tasks/                 # Tareas, conversaciones, perfiles, catálogo MCP y skills, orquestación
    migrations/                 # Migraciones SQLite versionadas
    src/sqlite/                 # Adaptador SQLite (escritor único)
    src/mcp/                    # Transporte stdio y aislamiento de servidores MCP
  boetos-review/                # Calidad: preparación del diff, prompts, validación, evals y benches
  boetos-provider/              # Proveedores de modelos, streaming, respuestas grabadas, juez y evaluaciones
tests/e2e/                      # Humo de frontend (Edge headless) y flujo nativo
scripts/                        # Medición y pruebas locales por script
Docs/                           # Especificación, ADR, registros y evidencia
```

Las reglas del dominio (`domain.rs` y los puertos de `repository.rs`) no importan Tauri, Tokio ni SQLite. `service.rs` orquesta los casos de uso sobre Tokio, y los adaptadores de cada crate (`sqlite.rs`, `mcp.rs`, `executor.rs`, `tools.rs`) son los únicos que dependen de SQLite, de procesos del sistema o de la API del SO. La aplicación decide cuándo persistir y emitir; los adaptadores satisfacen las interfaces (`trait` de Rust) definidas por los casos de uso. El punto de composición en `src-tauri` elige e inyecta los adaptadores al arrancar. Tauri expone comandos específicos, sin acceso genérico a terminal, archivos ni red desde el WebView. El crate `boetos-review` es código puro y determinista: se prueba sin red ni proveedor.

## Piezas intercambiables

| Puerto | Adaptadores iniciales o previstos | Contrato que deben respetar |
|---|---|---|
| `TaskRepository` | SQLite; memoria para pruebas | Cargar tarea e intentos, deduplicar creación, validar transiciones concurrentes y guardar estado, evento y resultado atómicamente. |
| `ActivityReader` | Consultas SQLite; memoria para pruebas | Leer proyección y cursor consistentes. Ambos adaptadores de persistencia de cada perfil comparten el mismo almacén. |
| `ConversationRepository` | SQLite; memoria para pruebas | Orden estable de mensajes; borrado según [DER](DER.md). Cuando borrar abarca conversaciones y tareas, usar una operación transaccional compartida. |
| `PreferencesRepository` | SQLite; memoria para pruebas | Leer y guardar preferencias y conservar valores predeterminados compatibles con datos antiguos. |
| `TaskExecutor` | Simulador; flujo con modelo; agentes externos más adelante | Declarar capacidades, informar etapas observables y distinguir resultado, error clasificado, pérdida de sesión y cancelación confirmada. |
| `ModelProvider` | Proveedor cloud; reproductor de respuestas grabadas para pruebas; Ollama más adelante | Declarar capacidades (salida estructurada, streaming, contexto máximo), destino local/remoto, uso de tokens y errores clasificados. La aplicación decide si puede enviar datos y qué proveedor asigna. |
| `CredentialStore` | Credential Manager, Keychain; almacén efímero para pruebas | Guardar, renovar o eliminar credenciales por referencia opaca; sin secretos en UI ni en repositorios. Las sesiones oficiales de agentes se gestionan en el agente. |
| `ActivityPublisher` | Canal local hacia Tauri; colector para pruebas | Publicar después de confirmar persistencia. El snapshot permite recuperar eventos omitidos. |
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

El estado del intento rige las transiciones; la **etapa** describe qué ocurre dentro de `running` y alimenta al avatar y al panel. Etapas del MVP: `preparing_input`, `sending`, `streaming`, `verifying`, `repairing`. Solo el servicio de tareas emite etapas, a partir de hechos observados. Un cambio de etapa se persiste como evento con su mensaje localizable; no admite porcentajes. Las etapas futuras (`planning`, `delegating`, `waiting_for_tool`, `waiting_for_approval`, `consolidating`) se añaden al contrato con una nueva versión.

## Ejecución, cancelación y recuperación

- El MVP ejecuta una tarea a la vez con un flujo fijo. `start_task(request_id, input)` registra tarea e intento atómicamente, devuelve sus IDs y ejecuta en segundo plano. Un mismo `request_id` con la misma entrada devuelve la tarea existente; con otra entrada se rechaza.
- Comandos iniciales: `start_task`, `cancel_task`, `get_activity`, `get_task`, `subscribe_stream`. Cerrar ventanas no cancela el trabajo. Salir de la app inicia el apagado del runtime.
- Una transición o cambio de etapa persistido genera un evento con secuencia global, versión de contrato, `task_id`, `attempt_id`, estado y etapa. Estado y evento se escriben en una transacción; se publica después del commit. El flujo parcial de texto es efímero y no es un resultado final.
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

Ningún error dispara reintentos automáticos de efectos externos; el MVP solo reintenta la reparación de formato descrita arriba.

## IPC, ventanas y rendimiento

Presupuestos y protocolo de medición en [Rendimiento](PERFORMANCE.md).

- **Contrato tipado:** los comandos, eventos y DTO se definen en Rust, en `src-tauri/src/contract.rs`, y sus tipos TypeScript se generan con `ts-rs` a `src/shared/ipc.generated.ts` (cómo regenerarlo y verificar el drift: [AGENTS.md](../AGENTS.md)). Un cambio de contrato incrementa `schema_version`.
- **Streaming:** usar `tauri::ipc::Channel` por suscripción para el texto parcial, con fragmentos agrupados cada 16–50 ms. Los eventos de estado y etapa siguen el canal de actividad persistida.
- **Ventanas:** cada ventana tiene su propio bundle (Vite multi-page). El avatar no carga chat, markdown ni ajustes; las secciones secundarias del panel se cargan de forma diferida. Medir panel precreado oculto frente a creación bajo demanda para la latencia del atajo.
- **Foco y clics:** el avatar no se activa al mostrarse ni al pulsarlo (ventana no activable en Windows; `NSPanel` no activante en macOS, evaluando el plugin comunitario `tauri-nspanel`). Las zonas transparentes dejan pasar los clics alternando `set_ignore_cursor_events` según una máscara de impacto. La transparencia en macOS requiere `macOSPrivateApi`, lo que excluye la Mac App Store (ver [ADR-0001](adr/0001-shell-de-escritorio.md)).
- **Controlador de gesto del avatar:** el avatar envía `begin_gesture(punto_de_agarre)` al pulsar sobre la silueta. Desde ese momento el host, en un adaptador nativo por SO:
  - desactiva el click-through;
  - sigue la posición global del cursor sincronizado con el refresco del monitor y mueve la ventana;
  - aplica el umbral de 6 px y el temporizador de 500 ms;
  - detecta la suelta del botón y la tecla Escape mediante el estado global de entrada, porque la ventana no está activa;
  - emite `gesture_click`, `gesture_drag_started`, `gesture_hang_started`, `gesture_released` y `gesture_cancelled`;
  - envía al avatar, por un `Channel` abierto solo durante el gesto, la velocidad del cursor (máximo 60 muestras/s) para el balanceo de `held`, la inclinación de `dragged` y la detección de `dizzy` ([Catálogo de animaciones](ANIMATION_CATALOG.md#animaciones-de-interacción-tomar-y-soltar)).

  Al soltar, ajusta la posición al área útil del monitor y la guarda por monitor. El seguimiento solo corre durante el gesto; en reposo no hay hooks ni temporizadores. No se usa `startDragging()` porque cede el movimiento al SO y el WebView deja de recibir la suelta. Reglas del gesto en [Movimiento](MOTION.md#interacción-directa).
- **Animación:** el host envía una señal explícita de visibilidad a cada ventana para pausar o reanudar; no depender solo de `visibilitychange`. Motor del avatar según [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md).
- **Persistencia:** SQLite en modo WAL con un único hilo escritor que serializa transacciones y conexiones de lectura separadas ([ADR-0003](adr/0003-acceso-a-sqlite.md)).
- **Arranque:** proveedores, credenciales y secciones secundarias se inicializan bajo demanda. Sin polling: bandeja, avatar y panel reaccionan a eventos.

## Evolución

### Suscripciones personales y API

Mantener dos modos explícitos: **API con clave propia** para proveedores de modelos, y **cuenta personal a través de un agente instalado** para Codex o Claude Code. La segunda opción aprovecha únicamente las capacidades que la herramienta oficial habilite para esa cuenta; no transforma la suscripción en un endpoint de chat genérico.

El adaptador inicia o comprueba el inicio de sesión usando la interfaz oficial de la herramienta; la herramienta mantiene su sesión. Boetos modela estados como `disconnected`, `connected`, `auth_required` y `usage_limited`, sin leer tokens de otras aplicaciones ni copiarlos a SQLite. Antes de habilitar cada adaptador, verificar que la versión, el plan y las condiciones vigentes permiten el flujo programático y su distribución desde una aplicación de terceros. Una integración por CLI o App Server puede tener condiciones distintas de un SDK embebido.

### Incorporación de módulos

Añadir otros proveedores cuando exista un segundo uso real y después de pasar la evaluación de calidad. Voz, agentes externos y modelos pesados se activan bajo demanda. El producto tiene un único Coordinador (agente), distinto del servicio de tareas (código), que puede reutilizar perfiles de subagentes o crear perfiles permanentes o temporales, con un catálogo compartido de herramientas y skills; ver [contratos de agentes](AGENT_PROTOCOL.md). MCP se reserva para herramientas; ACP o adaptadores específicos para sesiones de agentes. Evaluar Goose frente al flujo propio cuando existan necesidades de planificación y delegación comprobables; enriquecer el dominio antes de dividir el workspace en más crates.

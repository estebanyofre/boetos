# Estado de la implementación

Última actualización: 2026-12-19, sobre `develop` en `66061fd`. Este documento dice qué existe, qué se verificó y qué falta, fase por fase del [Plan de desarrollo](DEVELOPMENT_PLAN.md). No reemplaza los criterios de salida del plan: una fase cierra cuando se cumplen.

**Cómo leerlo.** *Verificado* significa que se ejecutó el comando en el equipo Windows de desarrollo o que se consultó el resultado correspondiente en GitHub Actions. *Reportado* indica pruebas que todavía no se repitieron localmente. *Según el código* significa que se leyó en el código y en los commits, sin ejecutar nada ni repetir la prueba. No hay equipo para las pruebas gráficas de macOS. El CI de GitHub Actions está pausado; la validación es local ([AGENTS.md](../AGENTS.md)).

## Por fase

| Fase | Estado | Verificado | Falta para cerrar |
|---|---|---|---|
| 0. Prototipo visual | Parcial | Frontend: `npm run check`, `npm run build` y `npm run test:e2e` pasan con IPC simulado. En el humo nativo de Windows, el avatar aparece sin robar el foco y el atajo abre el panel tanto precreado como diferido. Evidencia previa en `assets/evidencia/fase-0/2026-12-18-windows-*.png`, guardada fuera de Git. | Foco y escritura inmediata pendientes de verificación manual repetida. Gesto con ratón, click-through, bandeja y escala en varios monitores sin probar nativamente. Prototipo en Rive. Mediciones PERF-01 en ambos sistemas. Todo macOS. ADR-0001 y ADR-0002 siguen en propuesta. |
| 1. Flujo vertical | Cerrada en Windows | `cargo test --workspace --locked` pasa en Windows. `review-evals`: 30/30, 0 referencias inventadas y sin regresiones contra la línea base. Prueba nativa de punta a punta en Windows (`npm run test:native`, proveedor simulado local): iniciar, reparación, cancelación y 401; ocultar el panel durante una tarea deja que el intento llegue a `completed` en la base y al reabrir muestra el resultado persistido sin reenviar; tras un reinicio forzado con los mismos datos aislados el historial vuelve idéntico y el resultado guardado sigue consultable. Registro: [2026-12-18-fase-1-windows](registros/2026-12-18-fase-1-windows.md). ADR-0003 aceptado con esa evidencia. | Repetir en macOS cuando haya equipo. |
| 2. MVP instalable | En curso | Golden set de 30 casos y canal completo con respuestas grabadas (`real-evals --replay`). En la corrida registrada: 42 pruebas del host, incluida una revisión grabada de punta a punta, e instalador NSIS generado con `npm run tauri build` (4,88 MiB), instalado en silencio en un directorio limpio; la app instalada verificó que avatar y panel cargan el frontend empaquetado desde `tauri.localhost`, y la desinstalación silenciosa retiró archivos y registro. El flujo nativo verificó arranque y revisión con el binario release. Después de esa corrida se agregaron pruebas y cambió el icono: conteos y tamaño requieren corrida local para confirmar. | Instalador sin instalar ni probar en equipo limpio, y sin firma. Flujo con proveedor real sin ejecutar nunca. Presupuestos de PERF-02 acordados. Primera evaluación real y su línea base. |
| 3. Voz y modelos | Empezado | Preset local de Ollama y catálogo de modelos evaluados, con pruebas. Interfaz de valoraciones 👍/👎 sobre el resultado completado, con marcación del estado activo; la prueba nativa confirmó que la valoración 👍 queda guardada en la base. Interfaz del catálogo en Ajustes: lista los modelos evaluados y copia sus parámetros al formulario, con aviso si el configurado no está certificado (verificado por e2e headless). | Voz sin empezar: exige equipos reales para medir. |
| 4. Delegación supervisada | Adaptador interno y orquestación | En una revisión dividida, cada subtarea recibe solo su grupo del plan confirmado y se ejecuta una por vez: hasta 32 grupos, 120 s por despacho y cancelación inmediata. El coordinador valida cada respuesta antes de consolidar. Las etapas `planning`, `delegating` y `consolidating` se muestran en el panel y en el avatar; el resultado lista las subtareas con sus referencias. Verificado con `cargo test --workspace --locked` y `npm run test:e2e`. Además hay delegación por orquestación ([ver más abajo](#orquestación-tk-1)), según el código y sin corrida local. | Adaptadores externos y cuentas oficiales, perfiles mixtos, evaluación con proveedor real y aislamiento de herramientas con acceso al disco. Verificar la orquestación en la app nativa. |
| 5. Perfiles y catálogo | SQLite (0004, 0006 y 0007), IPC exclusivo del panel y pasarela MCP | Ajustes tiene solapas separadas: «Perfiles de modelo» (administrar perfiles, asignar y revocar ítems), «Servidores MCP locales» (registrar, descubrir, habilitar, ejecutar manualmente, revocar y consultar las últimas 50 llamadas) y «Skills» (crear, aprobar propuestas de agentes y eliminar). El host valida vigencia y modelos con `modelos.json`. Sin modelos evaluados no se habilita el alta de perfiles ni la ejecución. `medium` representa el comportamiento predeterminado. Verificación sin escritorio: `cargo test --locked -p boetos --lib mcp_ipc` con Node local y canal Tauri, `npm run test:e2e` con IPC simulado. | Validación nativa final, certificación de niveles, skills y aislamiento de acciones autónomas. |
| 6. Conectores | Dominio en memoria | Correo/calendario con credencial revocable. Rechaza borradores preaprobados o duplicados; exige aprobación y credencial vigente al enviar. | Adaptadores reales y envío efectivo. |
| 7. Ecosistema | Registro en memoria | Verificación Ed25519 de manifiesto y archivos UTF-8 con claves públicas externas, licencia obligatoria, validación léxica de rutas y baja por id. | Distribución y revocación de claves, formatos y motores, aislamiento efectivo, instalación persistente y prueba con terceros. |

## Qué existe

- **Workspace Cargo** en la raíz: `src-tauri` (shell) y los crates `boetos-tasks`, `boetos-review` y `boetos-provider`. Rust 1.100.0 y Node 24 fijados.
- **Frontend Svelte 5** con dos entradas, `avatar.html` y `panel.html`: avatar SVG por capas con las animaciones MVP; panel con conversación, historial, vista de actividad de agentes y ajustes por solapas (revisión de diffs, galería del avatar, proveedor de conversación, agentes, automatizaciones, skills, servidores MCP y perfiles de modelo); localizado en español e inglés.
- **Shell:** bandeja, atajo, ventanas no activables, gesto del avatar en el host, credenciales en el almacén del sistema operativo, preferencias en SQLite y registro en `<datos>\logs\boetos.log` con rotación (5 × 2 MiB), nivel `BOETOS_LOG` y errores del frontend; nunca registra contenido.
- **Tareas:** ciclo de tarea, intento y etapa con cancelación, límites de tiempo, recuperación y metadatos del intento; preferencias, conversaciones y valoraciones; repositorios en memoria y SQLite con el mismo contrato.
- **Revisión:** preparación del diff, validador, reparación única, borrador legible durante el streaming, referencias resueltas a ruta y líneas; ejecutor con proveedor real y flujo grabado.
- **Orquestación:** agentes, ejecuciones, automatizaciones y protocolo de acciones (migración 0008).
- **Proyectos y trabajos de terminal** (migración 0009): carpetas registradas y lanzamiento de `codex`, `claude` u `opencode` dentro de ellas.
- **Evaluación:** golden set versionado, línea base, runner con proveedor real con consentimiento de gasto, juez con rúbrica y exportación de muestra para contraste humano.
- **CI** en `.github/workflows/ci.yml` para Windows y macOS, pausado por ahora; la validación es local.

## Limitaciones conocidas

- **Permisos de orquestación:** `orchestra_manage` y `orchestra_run_steps` llegaron en `8f64c80` y `44ed01f` sin entrada en `build.rs` ni en la capability del panel; leído en el código, el panel nativo no podía listar ni modificar agentes, automatizaciones, ejecuciones ni proyectos, porque el e2e simula el IPC. La corrección (`build.rs`, capability del panel y permisos generados) está en el árbol de trabajo, sin commitear al 2026-12-19; falta repetir la prueba nativa.
- **Foco al abrir el panel en Windows (UX-01):** intermitente en el humo nativo. Sobre `74fcdbe`, una corrida con panel precreado abrió la ventana sin enfocarla. Tras corregir el detector que confundía ventanas ocultas de WebView2 con el panel, tres corridas con panel precreado y tres con panel diferido abrieron el panel y aceptaron texto sin clic. Falta repetir con otra aplicación activa y en varios DPI antes de cerrar el caso.
- **Sin proveedor real:** ninguna revisión se ejecutó todavía contra un modelo real, ni la evaluación ni el juez. Las grabaciones del golden set están escritas a mano: miden preparación, validación y reparación, no la calidad de un modelo. Ningún modelo está certificado en el catálogo.
- **Prueba nativa del flujo completo sólo en Windows:** iniciar, ocultar, cancelar y reiniciar se verificaron nativamente con proveedor simulado; falta repetirla en macOS (sin equipo). El flujo con proveedor real sigue sin ejecutarse nunca. Además, tras un cierre a la fuerza el primer relanzamiento puede dejar el panel en blanco (WebView2 se engancha al proceso moribundo de la instancia anterior); el siguiente arranque sale limpio y la prueba reintenta (registro de fase 1).
- **macOS:** GitHub Actions ejecuta los pasos de compilación y verificación. Queda pendiente la demo gráfica, incluida la prueba de clic en zonas transparentes, en un equipo identificado.
- **Rendimiento:** los números de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md) son referencias de pasadas cortas. No hay presupuestos acordados. El humo nativo no mide memoria ni CPU en reposo.
- **Skills sin asignación efectiva:** el orquestador inyecta todas las skills aprobadas en cada ejecución; la asignación de skills a perfiles se guarda, pero hoy no cambia el prompt de ningún agente.

## Versiones mayores no adoptadas (TK #43, 2026-12-20)

- **npm:** `@types/node` se mantiene en 24.x (24.19.5) para que TypeScript valide las API de Node 24.21.0, fijado en [`.node-version`](../.node-version). Los tipos 26.x podrían dar por disponibles API que Node 24 no ofrece.
- **Rust:** las últimas versiones estables de las 36 dependencias directas externas del workspace en crates.io están dentro de los rangos declarados en los `Cargo.toml`, incluidas las dependencias de desarrollo, compilación y plataforma.

## Decisiones que necesita el proyecto

1. **Equipo macOS** para probar la parte gráfica nativa y medir el rendimiento.
2. **Presupuestos de PERF-02** (bundle por ventana, arranque, benchmarks) a partir de mediciones repetidas.
3. **Rive:** crear el personaje en el editor para la comparación, u aceptar SVG + Web Animations API con las mediciones disponibles.
4. **Primera evaluación con proveedor real:** requiere una clave API y consentimiento de gasto; es facturable.
5. **Firma de código:** la publicación necesita firma en Windows y firma y notarización en macOS.
6. **Herramientas de terminal:** corren con los permisos de la persona y sin aislamiento. El modelo de seguridad exige acotarlas o aislarlas antes de habilitarlas para agentes ([Seguridad](SECURITY_MODEL.md#estado-de-la-integracion-de-agentes-externos)).

## Conversación con proveedor (TK #1)

- Existe: `boetos-provider` lista modelos desde la conexión real (OpenAI, Anthropic, compatibles, Ollama, Gemini) y conversa con streaming; `chat_ipc` (solo panel) guarda familia/URL/modelo en la sección `chat` de las preferencias y la clave en el almacén del SO. Responde con el agente principal (ver «Orquestación») e inyecta en su prompt todas las skills aprobadas (migraciones 0007 y 0008, solo instrucciones, hasta 30 000 caracteres). Ajustes muestra el formulario con la URL por defecto precargada, que se puede editar o restaurar, y el listado de modelos. La solapa Skills permite crear, aprobar propuestas de agentes y eliminar. Verificado con servidor HTTP falso y e2e headless con IPC simulado.
- Falta: probar contra proveedores reales, OAuth (requiere client IDs), edición de skills, ejecución autónoma de herramientas MCP, verificar la orquestación en la app nativa y voz.

## Orquestación (TK #1)

Según el código y los commits `8f64c80`, `44ed01f` y `66061fd`; sin corrida local.

- **Existe:** un agente principal único («Boetos», editable, no borrable) y subagentes con prompt, modelo (vacío usa el del proveedor de conversación) y tope de vueltas (1 a 20). El modelo pide acciones con bloques `boetos-action` ([protocolo](AGENT_PROTOCOL.md#protocolo-de-acciones)). Schedules, hooks y skills propuestos por un agente esperan aprobación; un subagente creado por el modelo queda usable de inmediato y sin delegar. Topes: 4 ejecuciones a la vez, 12 vivas, 4 acciones por respuesta, 30 disparos automáticos por hora. Las automatizaciones solo corren con la app abierta. Persistencia en la migración 0008; panel con vista de Actividad y solapas Agentes y Automatizaciones.
- **Límites:** cancelar una ejecución no cancela las que delegó; la ejecución no guarda proveedor, modelo ni versión del prompt; los resultados de subagentes no tienen esquema; la orquestación no emite etapas al avatar. El motor (`src-tauri/src/orchestrator.rs`) tiene pruebas en Rust con un modelo falso (delegación, filtrado de acciones y aprobaciones; `66061fd`), además de las de persistencia (`cargo test -p boetos-tasks --test orchestration --locked`) y el e2e con IPC simulado; todas requieren corrida local para confirmar.
- **Sin confirmar en la app nativa:** ver «Permisos de orquestación» en Limitaciones conocidas.

## Workflows (TK #53–#56; [ADR-0008](adr/0008-workflows.md) en propuesta)

Verificado con `cargo test -p boetos-workflows --locked` y `cargo test -p boetos-tasks --test workflows_sqlite --test workflow_runs_sqlite --test workflow_scheduler_sqlite --test migrations --locked`.

- **Existe (TK #53):** el crate `boetos-workflows` con el modelo (`boetos.workflow/v1`), el validador (rutas JSON exactas y códigos estables; ciclos, puertos, referencias entre nodos, cuerpos de bucle, permisos, disparadores y sub-workflows), el catálogo de 37 componentes con su búsqueda (BM25 en español e inglés), el motor de expresiones sobre `minijinja` y el puerto `WorkflowStore` con una implementación en memoria. El adaptador SQLite está en `boetos-tasks` (migración 0014, `workflow` y `workflow_version`, con versiones inmutables y estados). Los tipos TypeScript se generan en `src/shared/workflow-ipc` con chequeo de drift.
- **Motor e IPC (TK #54):** ejecuciones manuales y en seco, control de flujo y datos, avisos, voz a través del panel, llamadas al modelo, concurrencia por workflow, historial de intentos y recuperación al iniciar (migración 0015). El IPC `workflow_manage`, `workflow_run`, `workflow_runs` y `workflow_cancel` permite probarlo desde el panel; todavía no tiene pantalla propia.
- **Disparadores (TK #55):** el planificador (`engine/scheduler/`) corre en un tick de 30 s propio, con cursores persistidos por versión (migración 0016). `trigger.schedule` (cron reutilizado, hora local) con `catchup: skip|once|all` al arrancar y al volver de suspensión; `trigger.interval` relativo al último run; `trigger.hook` con los eventos de la app más `workflow_finished` y `workflow_failed` encadenados sin ciclos; `trigger.poll` con detección de cambio (`changed`, `unique` con huellas acotadas, `greatest`), `for`, `from`/`to` y cebado al activar. La sonda mide sin historial y su cursor se confirma solo si el run terminó bien. Topes separados de `agent_trigger` (60 disparos/hora y 4 simultáneos por defecto) y un interruptor «pausar todos». El IPC `workflow_scheduler` y `workflow_scheduler_set` expone topes y cursores. Solo corren workflows `active`, y solo con la app abierta.
- **Acciones del agente (TK #56):** en el chat, el agente principal busca componentes (`find_components`, con núcleo visible y plantillas `category:"template"`), los describe, valida y ensaya definiciones en seco, y las propone (`propose_workflow`) con una tarjeta de aprobación cuyo resumen se genera desde la definición. Aprobar activa; la autonomía solo aprueba+activa sola riesgos `read`/`notify` sin ampliar permisos (nunca `local_write`/`external`/`destructive`). Fuera de un chat, ninguna acción de workflows llega al anfitrión. Casos grabados pedido→definición en `crates/boetos-workflows/evals/`; la evaluación con proveedor real del flujo es manual y bloqueante (ver [Calidad](QUALITY_AND_EVALS.md)). El enlace «Ver en el editor» de la tarjeta queda deshabilitado hasta la ventana de #57.
- **Pendiente:** ventana y editor (#57 y #58), nodos de MCP, archivos y HTTP (#59). En el motor `flow.join` hace una sola continuación después de resolver las ramas; `mode: any` todavía no continúa antes de que terminen las demás. Sin verificación gráfica de voz, avisos, reinicio, suspensión ni CPU en reposo en Windows, y sin prueba manual con proveedor real del flujo del agente.
- **Límites conocidos:** el validador comprueba que los permisos declarados cubran lo que un componente necesita (por ejemplo `llm.call` exige un tope de tokens), pero la verificación fina por ruta, dominio o herramienta llega con los componentes que la usan (#59); un parámetro de texto que contenga `{{` o `{%` se trata como plantilla. Un workflow con disparador automático no puede declarar entradas obligatorias sin `default`.
- **Convivencia:** los schedules y hooks de `agent_trigger` no cambian ni se migran.

## Proyectos y trabajos de terminal (TK #1)

Según el código y el commit `df26876`; sin corrida local.

- **Existe:** proyectos (carpetas registradas por la persona) y trabajos de terminal que lanzan `codex`, `claude` u `opencode` dentro de esa carpeta, sin shell (migración 0009; [protocolo](AGENT_PROTOCOL.md#proyectos-y-trabajos-de-terminal)). Los que inicia la persona arrancan en cola; los que propone un agente esperan aprobación. Tope de 6 trabajos vivos, aviso a los 300 s sin salida y cola de salida de 20 000 caracteres. Acciones de agente `list_projects`, `project_status`, `run_cli`, `cli_status` y `cancel_cli`, y hooks `cli_finished`, `cli_failed` y `cli_stalled`. Solapa Proyectos en Ajustes y controles en Actividad.
- **Límites:** las herramientas corren con los permisos de la persona y sin aislamiento ([Seguridad](SECURITY_MODEL.md#estado-de-la-integracion-de-agentes-externos)); fuera de Windows, cancelar solo mata al proceso directo. Las pruebas nuevas (`tests/orchestration.rs`, `tests/migrations.rs`, e2e y las unidades de `cli_runner` y `project_watch`) requieren corrida local.

## Diferencias entre la especificación y la implementación

Leídas en el código de `develop`. No son errores de código: son puntos donde un documento pide algo que la implementación todavía no hace, o hace de otra manera. En cada hace falta decidir si se cambia el código o el documento.

| Documento | Dice | Implementación |
|---|---|---|
| [Movimiento](MOTION.md), [Catálogo de animaciones](ANIMATION_CATALOG.md), UX-03 | `success_soft` se dispara con `completed` con advertencias | Solo lo dispara la simulación: el host proyecta las tareas reales sin `warnings`. |
| Catálogo de animaciones | El tecleo de `executing` sigue la llegada real de fragmentos | El avatar solo recibe estado y etapa; el tecleo responde a los fragmentos solo en la demo del navegador. |
| Movimiento | Tokens `spring.snappy` y entrada `attention`; reposo tras «un tiempo configurable» o «modo silencioso» | Solo existe `spring.gentle`; no hay entrada `attention`; el reposo llega a los 5 minutos fijos y no hay modo silencioso. |
| Movimiento, UX-05 | Menú contextual con «ajustes»; bandeja y atajo mueven a esquinas o al centro; el personaje queda con al menos el 60 % visible | El menú contextual no tiene ajustes; el atajo solo centra; la ventana queda siempre completa dentro del área útil. |
| Catálogo de animaciones | `character.json` y paquetes de personajes | Existen como [temas de personaje](#temas-de-personaje-31) (`theme.json` + `character.svg`); `character.json` con segmentos y entradas por animación sigue sin existir. El único tema integrado es el robot (`Robot.svelte`); faltan las animaciones de ampliación. |
| [Experiencia visual y voz](VOICE_AND_AVATAR.md) | Personaje del MVP «propuesto: naranja o azul», redibujado por capas a 2–3× la resolución; elección final en la revisión estética de la fase 0 | El personaje es un robot con cara de pantalla dibujado como SVG por capas (`src/shared/avatar/Robot.svelte`), que escala sin perder con el DPI; no hay registro de la revisión estética. |
| [Rendimiento](PERFORMANCE.md), PERF-02 | El CI controla bundle, benchmarks y arranque, y una regresión bloquea | El CI solo mide el bundle y solo informa; los benchmarks y el arranque son herramientas locales. |
| [Arquitectura](ARCHITECTURE.md), TASK-02 | Límites de tiempo configurables | Solo al componer el servicio, por código; no hay ajuste de usuario. |
| [Coordinador, subagentes y catálogo](AGENT_PROTOCOL.md) | Perfiles versionados que ejecutan modelos, con nivel de razonamiento y configuración efectiva guardada por ejecución; agentes temporales; cancelación en cascada | Los perfiles no ejecutan modelos; el nivel no se envía a ninguna llamada; la ejecución no guarda configuración; no hay agentes temporales; cancelar una ejecución no baja en cascada. Detalle en «Estado actual» de cada sección. |
| Coordinador, subagentes y catálogo, CAT-01 | Skills asignadas por perfil | Todas las skills aprobadas entran en el prompt de todos los agentes. |
| [Seguridad](SECURITY_MODEL.md) | Vista previa antes de enviar; resultados delimitados | La conversación, los subagentes y las automatizaciones envían sin vista previa; los resultados de acciones vuelven al modelo sin delimitadores. |
| Seguridad, Coordinador, subagentes y catálogo | Ejecución autónoma de MCP con aislamiento | El lanzador aislado existe, pero ninguna vía de la app lo usa. |

## Temas de personaje (#31)

Según el código y las pruebas locales descritas abajo; ver [ADR-0006](adr/0006-temas-de-personaje.md) y el [formato](ANIMATION_CATALOG.md#temas-de-personaje).

- **Existe:** un tema es una carpeta `theme.json` + `character.svg`. Integrados en el binario (`src-tauri/themes/`: el robot `boetos-robot`, que dibuja Svelte, y los personajes con `character.svg` propio) y de la persona en `<datos>\themes\`. El host (`themes.rs`, `theme_ipc.rs`) valida el manifiesto, rechaza SVG con scripts, `on*` o referencias externas, omite temas inválidos con un aviso y guarda el tema por defecto en `<datos>\theme.default`. Cada tema controla la paleta de la app, el efecto de aparecer y desaparecer (`ring`, `burst`, `bubbles`, `glitch`, `fade`), el tono y la onda de los sonidos y la silueta clicable. Ajustes › Avatar lista los temas con miniatura, elige el predeterminado, abre la carpeta, recarga y borra los de la persona. El cambio aplica en vivo en avatar y panel.
- **Verificado:** `cargo test -p boetos --lib themes --locked` (8 pruebas), `export_ipc --check`, `npm run check`, `npm run build` y `npm run test:e2e` (cambio de colores en vivo, borrado con confirmación, avatar con otro dibujo, silueta y VFX). **No verificado:** la app nativa (carpeta de temas real, `explorer`, máscara de clic con otra silueta) ni macOS.
- **Personajes integrados:** robot teal, **Alien burbuja** (#33: `bubbles`, tono agudo `sine`) **Astronauta naranja** (#34: `burst` cálido, tono grave `triangle`; único sentado, con el cubo holográfico en la mano) **Criatura rosa** (#35: `glitch` con división RGB y barras de interferencia, `square` agudo; bolso en bandolera fijo al cuerpo) y **Robot verde** (#36: `ring` verde, `sawtooth` medio; pulgar arriba y caja de herramientas que apoya en el suelo cuando la mano está ocupada). Con ellos quedan integrados los cinco personajes de la lámina de concepto. Los integrados con SVG se validan igual que los de la persona y un contrato de pruebas en `themes.rs` exige las clases, las seis expresiones, los accesorios de pose, ids de degradado únicos, silueta, saludo es/en y contraste legible de la paleta. El e2e renderiza cada personaje con la tubería real.
- **Falta:** firma y distribución de temas; que las poses del avatar con un SVG de tercero se vean bien depende de que cumpla el contrato de clases.

## Preguntas del agente a la persona (#39)

- **Existe:** acción `ask_user` ([protocolo](AGENT_PROTOCOL.md#preguntas-a-la-persona-ask_user)). El agente del chat manda de 1 a 6 preguntas (título, pregunta, descripción y selección simple o múltiple, con 2 a 6 opciones de texto y descripción). El host las normaliza, agrega siempre al final la respuesta libre, guarda el bloque dentro del mensaje y termina la vuelta. Subagentes y automatizaciones no pueden preguntar. El panel (`QuestionFlow.svelte`) muestra una pregunta por paso, con barra de progreso, opciones en tarjetas (radio o casilla), atajos `1–9`, `Enter` y `Alt+←/→`, y un resumen final con «Enviar respuestas». Ese botón manda todas las respuestas en un solo mensaje. El bloque queda luego en solo lectura, como respondido o descartado. Lo elegido se conserva en `localStorage` hasta enviar. La voz lee las preguntas, no el JSON.
- **Verificado:** pruebas de dominio (lectura, topes, opción libre, escape de comillas invertidas y bloques falsificados) y del orquestador con un modelo falso: en el chat la vuelta termina con el bloque sin otra llamada; sin chat se contesta «no hay nadie a quien preguntar»; un bloque escrito por el modelo se desarma. El e2e headless con IPC simulado cubre obligatoriedad, ida y vuelta, teclado, resumen, envío único, solo lectura y descarte. **No verificado:** la app nativa y un proveedor real (que el modelo use bien la acción).

## El agente cambia ajustes y usa MCP (#48 a #51, ADR-0007)

- **Existe:** acciones `get_settings`, `change_setting`, `open_settings`, `list_mcp_servers`, `add_mcp_server`, `remove_mcp_server`, `set_mcp_tool`, `list_mcp_tools` y `call_mcp_tool` ([protocolo](AGENT_PROTOCOL.md#ajustes-y-mcp-por-pedido-tk-48-a-51-adr-0007)). Registro de ajustes con sensibilidad (`settings_registry.rs`): lo inofensivo rige con «Deshacer», lo sensible y todo lo de MCP pide aprobación en una tarjeta del chat (`ProposalCard.svelte`, `ChangeCard.svelte`) aunque la autonomía esté activa. Copia de los ajustes de interfaz en el host (`ui-settings.json`). Permisos «siempre» por herramienta (migración 0013, `mcp_grants`) con revocación en Ajustes → MCP. Servidores remotos por HTTP con token en el almacén del SO (`McpHttp`) y alta manual desde Ajustes. Servidores `npx`/`uvx` en Windows se envuelven con `cmd.exe /d /c`.
- **Verificado:** pruebas de dominio y de pasarela (`tests/agent_tools.rs`: asignación, permisos, revocación, descriptor cambiado, remoto con token correcto e incorrecto), del registro de ajustes, del parseo y de la neutralización de bloques; e2e headless de la tarjeta (secreto obligatorio, casilla, resolución y «Deshacer»). Evaluaciones grabadas sin regresiones.
- **No verificado:** la app nativa en Windows (arranque real de `npx`/`uvx`, tarjetas con la ACL de Tauri) y un proveedor real (que el modelo use bien las acciones): la evaluación con proveedor real es facturable y se corre a mano.
- **Falta:** OAuth para servidores MCP remotos (hoy solo token Bearer); aislamiento del proceso local propuesto por el agente.

## Inicio con el sistema (#14)

- Existe: Ajustes › General tiene un interruptor «Iniciar Boetos con el sistema». Usa `tauri-plugin-autostart` (clave Run del registro en Windows, LaunchAgent en macOS) mediante los comandos `get_autostart` y `set_autostart` (solo panel, en el manifiesto y la capability). El estado mostrado es el que informa el sistema, no el pedido.
- Verificado: e2e headless con IPC simulado y compilación. **No verificado**: el registro real en el SO. En una compilación de desarrollo registra el ejecutable de debug; activalo solo desde una instalación real.

## Autonomía de los agentes (#1)

- Existe: Ajustes › Agentes tiene «Los agentes actúan sin pedir aprobación», activada por defecto. Con ella, lo que un agente crea (schedules, hooks, skills, trabajos de terminal) rige de inmediato; sin ella queda pendiente de aprobación. La elección se guarda en `autonomy.flag` dentro de la carpeta de datos. Los topes (4 ejecuciones simultáneas, 30 disparos automáticos por hora, 6 trabajos de terminal vivos) rigen siempre.
- Secretos: las claves viven en el almacén del SO (Credential Manager / Keychain, cifrado por el sistema) por referencia y no pasan por SQLite ni vuelven a la UI.

## Voz (TK #1, ADR-0004)

- Existe: crate `boetos-voice` con los traits `SpeechToText` y `TextToSpeech`, un `VoiceRegistry` que elige el motor por id y los motores de OpenAI (`audio/transcriptions`, `audio/speech`) y Gemini (audio en línea para reconocer, modelo TTS con PCM envuelto en WAV para hablar). El host suma la síntesis nativa del sistema (WinRT/AVSpeech, crate `tts`). Ajustes › Voz elige motor, modelo y voz por lado, guarda la clave de cada motor en el almacén del SO y permite decir en voz alta las respuestas. El chat tiene un botón de micrófono (un toque graba, el siguiente transcribe al cuadro de texto) y uno para callar la voz. La configuración vive en `voice.json` sin secretos.
- Verificado: 9 pruebas de `boetos-voice` con un servidor local falso (peticiones, errores, cancelación, intercambio de motor) y el e2e headless con micrófono falso del navegador. **No verificado**: micrófono y permisos reales en WebView2, claves y servicios reales, la voz del sistema.
- Falta: reconocimiento nativo del sistema (Windows.Media.SpeechRecognition / SFSpeechRecognizer), push-to-talk con atajo global, voz en streaming y mediciones de latencia.

## Memoria persistente (#15)

- Existe: migración 0010 (`memory_item`, `memory_link`). Cada memoria tiene categoría (preferencia, dato, persona, proyecto, decisión, procedimiento, otra), título, contenido, quién la guardó y la conversación de origen (sin clave foránea: borrar el chat no borra el recuerdo). Vida mínima de 30 días (restricción de la base y del dominio): después puede ser permanente o durar más; las vencidas se ocultan y se purgan al arrancar. Una persona puede borrar siempre; un agente solo si ya cumplió 30 días. Relaciones dirigidas con nombre entre memorias (el grafo).
- El agente usa las acciones `remember`, `recall`, `forget`, `link_memories` y `memory_source` (devuelve los últimos mensajes del chat de origen para ver el contexto); su prompt de sistema lista las 25 memorias más recientes. Ajustes › Memoria muestra el listado por categoría, permite agregar a mano, cambiar la duración, borrar, abrir el chat de origen y relacionar, con un mapa SVG de relaciones.
- Verificado: 7 pruebas de repositorio (vida mínima, vencimiento, purga con relaciones, borrado por agente, filtros, relaciones), prueba del motor con un modelo falso (recordar en un chat, consultar el origen, no poder olvidar una memoria joven) y e2e headless con capturas revisadas. **No verificado**: uso con un proveedor real.
- Falta: búsqueda semántica (hoy es por texto), reordenar el grafo a mano y exportar/importar memorias.

## Pantalla de bienvenida, reconocimiento local y avatar (#1)

- Pantalla de bienvenida (`splash.html`, ventana `splash` sin IPC): aparece al arrancar y se cierra 5 s después de que avatar y panel terminaron de cargar (con `BOETOS_LAZY_PANEL` solo espera al avatar); si alguna página no avisa, se cierra a los 60 s. Solo se verificó la página en el navegador; el cierre temporizado y el orden con las otras ventanas requieren la app nativa.
- Reconocimiento local (ADR-0005): motor `whisper-local` con `whisper-server` de whisper.cpp lanzado por la app en loopback. Verificado con el binario oficial y `ggml-tiny` (prueba `--ignored` de `voice_ipc`). Las grabaciones del panel viajan como WAV mono 16 kHz. Falta descarga guiada del binario y modelo.
- Avatar: se quitaron los hologramas de «analizando» y «ejecutando» (el panel que aparecía debajo del avatar).

## faster-whisper, chats fijados, audio por mensaje y listas de modelos (#1)

- Motor `faster-whisper` (Python, CPU): la app copia `faster_whisper_server.py` a `<datos>/voice/` y lo lanza en loopback con el mismo protocolo que whisper.cpp; el modelo (`tiny`, `base`…) se descarga solo la primera vez. Requiere `pip install faster-whisper`. Verificado con `tiny` (prueba `--ignored` `faster_whisper_server_transcribes_a_real_recording`: «Hello, Boettos. Please remember that I like short answers.»). Detalle: ADR-0005 (alternativa ahora implementada).
- Chats fijados: migración 0011 (`conversation.pinned`), comando `set_conversation_pinned`, botón de chinche en el historial; las fijadas van arriba. Pruebas de contrato en memoria y SQLite.
- Cada respuesta del asistente tiene un botón para escucharla las veces que se quiera (con el motor de síntesis configurado); el mismo botón la detiene.
- Modelos: la pestaña de agentes ofrece una lista con los modelos que devuelve el proveedor del chat, y la del proveedor los carga sola si ya hay clave. Sin proveedor o sin respuesta cae al campo de texto.
- Los errores de voz del chat ahora tienen margen lateral y ya no se pegan al borde del panel; el de configuración inválida indica dónde corregirla.

## Escucha en vivo, escucha activa y avatar reactivo (#17)

- `Listener` (`src/panel/listen.svelte.ts`): detecta voz por volumen y parte el audio en tramos; mientras se dicta, cada 2,5 s transcribe lo grabado y reemplaza el texto del campo (parciales con el motor configurado). Tras `silenceSeconds` de silencio (por defecto 3; 0 = no) envía el mensaje solo. Preferencias (live, silencio, frase) en `localStorage` de la ventana del panel, editables en Ajustes › Voz.
- Escucha activa: botón de auriculares; oye de forma continua y abre un mensaje al reconocer la frase (por defecto «hola boetos», tolerante a errores del reconocedor); no escucha mientras la app habla o responde y se apaga al ocultar el panel. Con un motor de nube, todo lo hablado mientras está encendida va a ese motor: se recomienda un motor local.
- Avatar: nueva pose `listening` (ondas) con el micrófono abierto; `tooling` (llave y engranaje) cuando el agente ejecuta una acción; el chat dicta «pensando» (borrador vacío) y «escribiendo» (llega texto, con teclado). Las señales viajan panel → avatar por `localStorage` (`boetos:listening`, `boetos:chat-phase`). Falta verlo en la app nativa.
- Prueba e2e con un micrófono falso determinista (tono de 0,8 s y silencio). Sin verificar con micrófono real ni con la escucha continua en uso prolongado.
- Web Speech API (#17): opción «El navegador» en Ajustes › Voz para dictar y para la escucha activa con `SpeechRecognition` (parciales instantáneos, sesión que se reabre sola). Depende del navegador embebido y usa su servicio en la nube; si no existe o falla, avisa con `speech_unavailable`. Probada solo con un reconocedor falso; no se sabe si WebView2 (Windows) o WKWebView la ofrecen con audio real.
- Reconocimiento unificado (#17): `SpeechRecognizer` (`src/panel/recognizers.ts`) es el puerto común del panel; `HostRecognizer` cubre todos los motores del host (OpenAI, Gemini, whisper.cpp, faster-whisper…) y `BrowserRecognizer` la Web Speech API, que figura en el selector de motores de voz a texto (`web-speech`, registrado en el host solo para listarlo) igual que los demás. `Listener` no distingue motores. Agregar otro motor = otra implementación del puerto o un motor nuevo del host.
- Tamaño del panel (#17): asas invisibles en bordes y esquinas (`startResizeDragging`) y tamaños Chico/Normal/Grande en Ajustes › General; el último tamaño se recuerda en el almacenamiento local. Verificado solo con el IPC simulado: falta probar el arrastre en la ventana real (transparente, sin decoraciones, con 14 px de margen).


- Automatizaciones con cron (5 o 6 campos, hora local, mínimo 60 s entre disparos; migración 0012, escritor de cron en el panel) (#18).
- Avatar: insignia roja de micrófono activo, aviso sonoro y reacción al oír la frase de activación (#19).

- Las herramientas que usa el agente se muestran como notas aparte (chip), con descripción legible, fuera del texto y sin lectura en voz alta (#20).

- Acciones del agente 
otify, 
ew_chat y speak; un schedule terminado deja su resultado en un chat nuevo y un aviso del sistema (#21). Audio/voz aprobado por la persona tras la prueba manual.

- Push-to-talk global (Ctrl+Mayús+M) y instalador MSI con scripts/build-installer.ps1 (#24). Efectos visuales y sonoros del avatar al aparecer/desaparecer (#23) y sonidos con interruptor (#22).

- OAuth 2.0 con PKCE por navegador (loopback), configurable por plataforma en Ajustes; tokens en el almacén del SO y usados como Bearer por el chat (#25). Falta la prueba con una plataforma real (registrar la app y su client ID).

- Reconocimiento de voz nativo de Windows (motor `system`, SAPI por PowerShell, sin red): implementado y registrado detrás de la interfaz de voz a texto (#32). Requiere el idioma de voz instalado en Windows; sin él avisa en el panel. No verificado con un reconocedor real (este equipo no tiene ninguno); macOS pendiente.

# Rendimiento

Boetos debe poder quedar abierto todo el día sin notarse, responder al instante al atajo y animar con fluidez. Este documento fija **hipótesis iniciales** que la fase 0 debe medir; no son compromisos hasta que se acuerden con datos (PERF-01). PERF-02 convierte los presupuestos acordados en controles de CI.

## TK #203: tareas, chat y workflows

Equipo: AMD Ryzen 7 4800H, Windows (build 26300), Rust 1.100.0, Node 24.21.0.
La referencia es `9c14150` (TK #204). Cada prueba usa su propia base de
datos temporal. Se miden 30 muestras tras cinco lecturas de calentamiento;
el p95 es la muestra 29, ordenada de menor a mayor. No se usa la
configuración ni el proveedor de la persona.

1. Desde la raíz, ejecutar `cargo test --release -p boetos-tasks --test perf_203 --locked -- --ignored --nocapture`.
   La prueba prepara lotes de 100 y 5.000 tareas completas con resultado y
   un chat del mismo tamaño, con mensajes sintéticos de 272 bytes. Mide la
   lectura y materialización en SQLite/WAL del snapshot y del contexto del chat.
   Para la referencia se usa `messages()` y se toma la última ventana de 40
   mensajes en memoria; después se usa `recent_messages(40)`.
2. Con Boetos cerrado, correr `npm run build`, `cargo build -p boetos --features custom-protocol --locked`
   y `python tests/e2e/perf_203.py --visible`. Mide `get_activity` hasta la recepción en el
   WebView2 y, por separado, el botón Actividad hasta que aparece su campo de
   objetivo. Este botón muestra los runs del agente: no espera el historial
   de revisiones, que se lee por páginas en la vista de revisión.

Tiempos en ms (mediana / p95):

| Operación | Datos | Antes | Después |
|---|---:|---:|---:|
| Snapshot SQLite | 100 tareas | 0,863 / 1,308 | 0,408 / 0,707 |
| Snapshot SQLite | 5.000 tareas | 41,894 / 50,753 | 0,257 / 0,415 |
| Contexto SQLite | 100 mensajes | 0,243 / 0,331 | 0,189 / 0,316 |
| Contexto SQLite | 5.000 mensajes | 7,758 / 9,038 | 0,080 / 0,161 |
| `get_activity` en WebView2 | 5.000 tareas | 262,700 / 346,700 | 15,100 / 24,800 |
| Abrir Actividad en WebView2 | 5.000 tareas | 7,500 / 13,300 | 11,700 / 15,700 |

El snapshot inicial incluye 50 tareas recientes y cualquier tarea activa más
antigua. `EXPLAIN QUERY PLAN` confirmó que SQLite usa el índice de fecha e id
para la página y parte del índice parcial de intentos activos para buscar
las tareas activas, sin barrer las terminadas. Lee juntos los intentos de las
tareas seleccionadas. El historial anterior sigue accesible con «Cargar
tareas anteriores», en páginas de 50. El contexto del modelo lee los últimos
40 mensajes por ordinal. La lista de workflows trae un resumen de su último
run; ocultar la ventana suspende sus relecturas hasta mostrarla otra vez.

Para comprobar el paralelismo en Windows, ejecutar el mismo script con
`--workflow-overlap`. Configura un proveedor lento en `127.0.0.1`, arranca
dos workflows y lee la traza local en cuanto llega el segundo pedido.
En la referencia el primer run ya estaba `completed`; con el cambio, al
leer la traza 17,1 ms después de los IPC de inicio ambos pasos seguían
`running`, y luego los dos terminaron `completed`.

## Hipótesis iniciales

| Escenario / métrica | Hipótesis | Cómo se mide |
|---|---|---|
| CPU en reposo (solo bandeja o avatar en `ready` o `standby`) | ≈ 0 % sostenido; sin despertares periódicos innecesarios | Media tras 5 min estabilizado, árbol de procesos completo |
| RAM del árbol de procesos: solo bandeja, avatar visible, panel abierto con tarea | Registrar; fijar presupuesto tras la primera medición | Working set privado (Windows) y memory footprint (macOS), indicando métrica |
| Latencia atajo → panel acepta texto | p95 < 150 ms en caliente; registrar arranque en frío | Marca de tiempo del atajo en Rust hasta foco del input confirmado por la UI |
| Fluidez del avatar animando | Sin frames largos (> 50 ms) en reposo y animación normal; objetivo 60 fps en transiciones | Long Animation Frames en WebView2; Instruments/Web Inspector en macOS |
| Seguimiento del cursor durante el gesto | La ventana sigue al cursor sin retraso perceptible: ≤ 1 frame de desfase en p95 a la frecuencia del monitor; CPU del seguimiento solo mientras dura el gesto | Marca de tiempo de la posición del cursor frente a la posición aplicada a la ventana; grabación de pantalla a alta frecuencia |
| Texto en streaming | Sin frames largos al recibir fragmentos; ≤ 1 actualización de DOM por frame | Misma instrumentación con un stream simulado rápido |
| Primer token visible | < 1 s desde que el proveedor entrega el primer fragmento | Diferencia entre recepción en Rust y pintura en la UI |
| Arranque en frío hasta bandeja disponible | Registrar; fijar presupuesto | Build release, equipo identificado |
| Bundle de la ventana del avatar | Mínimo posible; sin dependencias de chat/markdown | Informe de build por entrada |

`npm run test:native:chat` mide en Windows atajo, primer texto, cuadros durante el streaming y chat largo, con topes holgados que detectan trabas; los primeros números están en el [registro del 2026-12-23](registros/2026-12-23-fluidez-chat-windows.md). Son de un ejecutable de depuración; con `-- --release` mide el de release. `scripts/measure-idle.ps1` mide CPU y memoria en reposo ([registro](registros/2026-12-23-reposo-windows.md)). Ninguno reemplaza el protocolo de abajo.

## Técnicas obligatorias

| Área | Técnica |
|---|---|
| Build Rust | Perfil release con `lto = true`, `codegen-units = 1`, `strip = true`; evaluar `opt-level = "s"` frente a `3` midiendo. |
| Frontend | Svelte 5 compilado; una entrada Vite por ventana; secciones secundarias con import dinámico; un chat dibuja sus últimos 30 mensajes y suma los anteriores al subir, de a 5 por cuadro; fuentes en subconjunto; sin frameworks de UI pesados. |
| IPC | `tauri::ipc::Channel` para streaming, fragmentos agrupados cada 16–50 ms; eventos solo para cambios persistidos; tipos generados para evitar validaciones redundantes en JS. |
| Ventanas | Avatar no activable y con click-through en zonas transparentes; arrastre mediante el controlador de gesto nativo, sin IPC desde el WebView por cada movimiento del puntero y sin hooks globales fuera del gesto. Durante el gesto, el host envía al avatar como máximo 60 muestras de velocidad por segundo. Panel: medir precreado oculto frente a creado bajo demanda y elegir según latencia y memoria. |
| Animación | Ver [Movimiento](MOTION.md): pausa por señal del host, temporizadores en reposo, solo `transform`/`opacity`, lienzo acotado. |
| SQLite | WAL, `synchronous=NORMAL`, statements cacheados, un único escritor y lecturas en conexiones separadas ([ADR-0003](adr/0003-acceso-a-sqlite.md)). |
| Runtime | Actividad periódica acotada: sondeo de puntero del avatar en Windows (30 Hz, decide el click-through), tick de 30 s de schedules/hooks de `agent_trigger` y tick de 30 s del planificador de workflows (en reposo solo lista workflows activos; la medición solo ocurre al vencer). Inicialización diferida de proveedores, credenciales, voz y agentes; liberar recursos al desactivar funciones. CPU en reposo en Windows: 0,2–0,3 % de un núcleo ([registro](registros/2026-12-23-reposo-windows.md)). El audio de los sonidos se suspende al terminar cada uno. |
| Red | Cliente HTTP reutilizado con keep-alive; streaming desde el primer byte. |

## Protocolo de medición

- Builds release en equipos identificados (SO, versión, CPU, RAM, escala de pantalla).
- Escenarios: solo bandeja; avatar visible sin interacción; panel abierto durante una tarea simulada; avatar oculto frente a ventana destruida; panel precreado frente a bajo demanda.
- Cinco o más repeticiones; mediana y p95 para latencias. Arranque en frío tras reinicio del equipo o vaciado de caché cuando sea posible.
- Herramientas: Windows Performance Recorder/Analyzer y Administrador de tareas (indicando columna); macOS Instruments y `footprint`; DevTools de WebView2 y Web Inspector de Safari para frames.
- Si un escenario no cumple, perfilar, corregir y repetir en idénticas condiciones antes de proponer cambiar de renderer ([ADR-0001](adr/0001-shell-de-escritorio.md)).

## Controles en CI (PERF-02)

| Control | Umbral | Estado |
|---|---|---|
| Tamaño de bundle por ventana | Presupuesto acordado + 5 % | En el CI, solo informa; bloquea cuando exista `.github/workflows/bundle-budgets.json`. |
| Benchmarks `criterion` del núcleo (transiciones, snapshot, validador, preparación de diffs grandes) | Regresión > 10 % requiere justificación | Solo local: `crates/boetos-tasks/benchmarks/perf_02.rs` y `crates/boetos-review/benches/review.rs` (comandos en [referencias de la fase 0](registros/2026-12-18-fase-0-referencias.md)). Entran al CI cuando haya presupuesto y línea base. |
| Tiempo de arranque headless del núcleo | Presupuesto acordado | Solo local: `cargo run --locked --release -p boetos-tasks --example headless_startup -- 20`. |

El CI de GitHub Actions está desactivado hasta tener una corrida en verde; la validación es local, con los comandos de [AGENTS.md](../AGENTS.md).

Las mediciones de UI y memoria por SO se registran manualmente en cada entrega hasta disponer de equipos de CI con sesión gráfica.

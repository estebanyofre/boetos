# Medición local fase 0 (PERF-01)

Objetivo: medir las hipótesis de [Rendimiento](PERFORMANCE.md) en equipos identificados para (a) adjuntar mediciones a [ADR-0001](adr/0001-shell-de-escritorio.md) y [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md) cuando se pida su aceptación, y (b) acordar con datos los presupuestos que PERF-02 convertirá en controles de CI. **Este documento no acepta ADR ni fija presupuestos**: registra mediciones y deja las decisiones al flujo de ADR y al acuerdo de presupuestos.

Las pruebas visuales y de foco que acompañan cada sesión están en [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md).

## Principios (del protocolo de Rendimiento)

- Builds release en equipos identificados (SO y versión, CPU, RAM, escala de pantalla y monitores).
- Escenarios definidos y repetidos **cinco o más veces**; para latencias, reportar **mediana y p95**.
- Condiciones idénticas entre repeticiones: misma escala y tema, movimiento reducido desactivado (salvo que se mida), apps ajenas cerradas, equipo conectado a la corriente, sin perfilador activo mientras se mide.
- Registrar **qué herramienta y qué columna exacta** produjo cada valor.
- Si un escenario no cumple su hipótesis: perfilar, corregir y repetir en idénticas condiciones antes de proponer cambiar de renderer (ADR-0001).

## Preparación de cada sesión

1. Compilar en release con la misma receta que CI ([ci.yml](../.github/workflows/ci.yml)): `npm run build` (corre `check` y `vite build`; salida en `dist/`) y `cargo build --release --workspace --locked` en la raíz (el frontend corre antes: `tauri-build` exige que exista `frontendDist`). Anotar commit SHA y comandos exactos.
2. Registrar equipo, escala y monitores (plantilla).
3. «En frío» solo para la medición de arranque (M4): tras reiniciar el equipo o sin haber ejecutado la app antes en la sesión. El resto de las mediciones es «en caliente», tras 5 minutos estabilizados.
4. Ejecutar el checklist de [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md) en la misma sesión cuando aplique.

## Escenarios y métricas

Numeración M1–M12 como referencia estable para las plantillas y los registros.

| ID | Escenario | Métrica y cómo se mide | Hipótesis de [Rendimiento](PERFORMANCE.md) |
|---|---|---|---|
| M1 | Solo bandeja (avatar oculto o `standby`) | CPU % media del árbol de procesos completo tras 5 min estabilizados | ≈ 0 % sostenido; sin despertares periódicos innecesarios |
| M2 | Avatar visible en `ready` (sin interacción) | CPU % ídem; RAM del árbol | registrar |
| M3 | Panel abierto durante una tarea simulada | RAM del árbol | registrar |
| M4 | Arranque en frío hasta bandeja disponible | tiempo desde ejecutar el binario hasta ícono de bandeja activo (cronómetro sobre grabación de pantalla) | registrar; fijar presupuesto |
| M5 | Atajo → panel acepta texto (en caliente) | marca de tiempo del atajo en Rust menos marca de confirmación de foco del input en la UI (instrumentación con logs; ≥ 5 repeticiones, mediana y p95) | p95 < 150 ms; registrar arranque en frío aparte |
| M6 | Fluidez del avatar animando | frames largos (> 50 ms) en reposo y animación normal; objetivo 60 fps en transiciones | sin frames largos |
| M7 | Seguimiento del cursor durante el gesto | desfase entre posición del cursor y posición aplicada a la ventana, a la frecuencia del monitor (grabación de pantalla a alta frecuencia); CPU del seguimiento solo mientras dura el gesto | ≤ 1 frame de desfase en p95 |
| M8 | Texto en streaming (stream simulado rápido) | frames largos; actualizaciones de DOM por frame | sin frames largos; ≤ 1 actualización por frame |
| M9 | Primer token visible (proveedor simulado) | recepción del primer fragmento en Rust menos pintura en la UI | < 1 s |
| M10 | Avatar oculto frente a ventana destruida | RAM y latencia de volver a mostrar | comparar y decidir |
| M11 | Panel precreado oculto frente a creado bajo demanda | latencia del atajo (M5 en ambas variantes) y RAM | comparar y decidir ([Arquitectura](ARCHITECTURE.md): ventanas) |
| M12 | Bundle por ventana | informe del build: CI ([ci.yml](../.github/workflows/ci.yml)) o local: `node .github/workflows/scripts/check-bundle-size.mjs --dist <dist> --entries avatar,panel` | informe; presupuesto se fija con estos datos |

### Herramientas por plataforma

- **Windows:** Administrador de tareas o Process Explorer (indicar columna: «CPU», «Memoria privada en trabajo» del árbol de procesos de la app); Windows Performance Recorder/Analyzer para perfilar; DevTools de WebView2 (pestaña Performance, Long Animation Frames) para frames.
- **macOS:** Activity Monitor (% CPU) y `footprint` para memoria; Instruments (Time Profiler) para perfilar; Web Inspector de Safari para frames.
- **Resumen de muestras (mediana y p95):** `scripts/summarize-latency.ps1 -Path <mediciones.csv>` (funciona con pwsh en cualquier plataforma). El CSV usa columnas `scenario,milliseconds` y exige al menos cinco muestras por escenario, igual que este protocolo; devuelve `Samples`, `MedianMs` y `P95Ms` para copiar en la plantilla.

## Plantillas de registro

Una sesión genera `Docs/registros/<fecha>-fase-0-<windows|macos>.md` con esta plantilla. Completar solo con valores medidos: si algo no se midió, queda pendiente.

```markdown
# Medición fase 0 — <windows|macos> — <AAAA-MM-DD>

- Equipo: ver tabla de equipos en LOCAL_GRAPHICAL_TESTING.md; escala y monitores: <...>
- SO / versión: <...> · Tema: claro/oscuro · Movimiento reducido: off
- Commit: <sha> · Receta: <comandos exactos de compilación>
- Herramientas y columnas usadas: <...>

## Mediciones

| Escenario | Rep | Valor | Unidad | Condición (frío/caliente) |
|---|---|---|---|---|
| M5 | 1 | | ms | caliente |
| M5 | 2 | | ms | caliente |
| ... | | | | |

## Resumen

| Escenario | n | Mediana | p95 | Hipótesis | ¿Cumple? |
|---|---|---|---|---|---|
| M5 | 5 | | | p95 < 150 ms | sí/no/pendiente |

## Comparaciones para decisiones

| Variante | Métrica | Valor |
|---|---|---|
| Avatar oculto vs destruido (M10) | RAM / latencia | |
| Panel precreado vs bajo demanda (M11) | latencia atajo / RAM | |

## Pendientes y observaciones
- <lo no medido y por qué>
```

## De la medición al control de CI (PERF-02)

1. Completar el registro y adjuntar su resumen a las propuestas de ADR-0001 y ADR-0002 al solicitar su aceptación. El estado de los ADR no cambia en este paso.
2. Con las mediciones, **acordar** los presupuestos pendientes de [Rendimiento](PERFORMANCE.md): bundle por ventana, arranque (M4) y los que falten.
3. Crear `.github/workflows/bundle-budgets.json` con `{ "avatar": <KiB>, "panel": <KiB> }`. Desde entonces, [ci.yml](../.github/workflows/ci.yml) advierte al superar el presupuesto y **bloquea** al superar presupuesto + 5 %.
4. Los benchmarks del núcleo (`crates/boetos-tasks/benches/perf_02.rs`) y el arranque headless (`cargo run --locked -p boetos-tasks --example headless_startup -- 20`; acepta ≥ 5 muestras) ya existen: medirlos localmente y registrar los valores en la plantilla. Se agregan a CI cuando haya presupuesto acordado y baseline de regresión (umbral > 10 % de PERF-02); el control completo llega con el MVP según [Plan de desarrollo](DEVELOPMENT_PLAN.md).
5. Las mediciones de UI y memoria por SO se registran manualmente en cada entrega hasta disponer de equipos de CI con sesión gráfica.

### Valores de referencia del núcleo (2026-12-18)

Son una **primera referencia para acordar presupuestos, no umbrales**. Pasada corta: 20 muestras, `--warm-up-time 0.25 --measurement-time 0.75`. Equipo: ASUS TUF Gaming A15 FA506ICB, AMD Ryzen 7 4800H (8 núcleos, 16 hilos), 32 GiB de RAM, SSD NVMe, Windows 11 Home 10.0.26300, rustc 1.100.0.

Benchmarks (`crates/boetos-tasks/benchmarks/perf_02.rs`; estimación central que imprime Criterion):

| Benchmark | Memoria | SQLite WAL |
|---|---|---|
| Transición `sending→streaming` | 791 ns | 150 µs |
| Transición `running→completed` | 893 ns | 243 µs |
| Snapshot con 0 tareas | 216 ns | 28,5 µs |
| Snapshot con 100 tareas | 66,6 µs | 742 µs |
| Snapshot con 1000 tareas | 2,87 ms | 5,86 ms |

Arranque headless (20 muestras en el mismo proceso, sin vaciar la caché del SO):

| Escenario | Mediana | p95 |
|---|---|---|
| `headless_first_run` | 76,1 ms | 117,9 ms |
| `headless_reopen_empty` | 11,6 ms | 15,2 ms |

Preparación y validación (`crates/boetos-review/benches/review.rs`, una sola pasada corta con `--quick`): `preparation/240_files` 4,65 a 4,74 ms (unos 184 MiB/s) y `validation/recorded_response` unos 152 µs.

Con tan pocas muestras hay dispersión: las transiciones en SQLite variaron entre 130 y 281 µs, y `headless_first_run` dio una mediana de unos 39 ms en otra corrida. Antes de fijar cualquier presupuesto hay que repetir con las duraciones por defecto de Criterion y cinco o más corridas.

Comandos (los benchmarks tienen `Cargo.toml` y `Cargo.lock` propios para que Criterion no entre al lockfile raíz, por eso `cargo bench -p boetos-tasks` no los encuentra):

```sh
cargo bench --locked --manifest-path crates/boetos-tasks/benchmarks/Cargo.toml --bench perf_02
cargo run --locked --release -p boetos-tasks --example headless_startup -- 20
```

Arranque de la app medido por `scripts/native-smoke.ps1` (2026-12-18, build de depuración con `custom-protocol`, Windows 11 Home 26300, escala 125 %): avatar visible y panel precreado a los 1,6 s; atajo a panel visible en 75, 83 y 129 ms en tres corridas. Sobre el ejecutable release: listo en 1,7 s y atajo a panel en 72 ms. Es sólo una referencia: tecla sintética, sondeo de 100 ms, una corrida cada vez y sin el protocolo de cinco repeticiones ni arranque en frío.

### CPU y memoria del árbol de procesos en Windows (2026-12-18, release)

Medido con `scripts/native-perf.ps1` sobre el ejecutable release: 60 muestras de 1 s por escenario tras 5 s de asentamiento, con el equipo en uso normal. La CPU es la del árbol de procesos de la app (Boetos más los procesos de WebView2) como porcentaje de **un núcleo**; la memoria es la suma del working set privado (columna «Memoria privada en trabajo» del Administrador de tareas).

| Escenario | CPU mediana | CPU p95 | WS privado (mediana) | Procesos |
|---|---|---|---|---|
| Sólo bandeja (`BOETOS_TRAY_ONLY=1`, panel precreado) | 0,00 % | 1,55 % | 130,9 MiB | 8 |
| Avatar visible, panel precreado oculto | 0,00 % | 4,66 % | 121,2 MiB | 8 |
| Ídem, panel abierto | 0,00 % | 5,61 % | 120,2 MiB | 8 |
| Avatar visible, panel sin crear (`BOETOS_LAZY_PANEL=1`) | 0,00 % | 5,62 % | 88,0 MiB | 7 |
| Ídem, panel abierto, creado bajo demanda | 0,00 % | 5,44 % | 112,9 MiB | 8 |

Lecturas, todas provisionales:

- La mediana de CPU en reposo es 0 % en todos los escenarios, pero el p95 llega al 5,6 % de un núcleo (0,35 % del equipo): hay despertares cortos que conviene localizar antes de dar por buena la hipótesis de «sin despertares periódicos innecesarios».
- Precrear el panel cuesta unos 33 MiB y un proceso mientras está oculto. Falta medir la latencia de crearlo bajo demanda antes de elegir.
- Ocultar el avatar no ahorra memoria: su WebView sigue vivo. El escenario «avatar oculto frente a ventana destruida» sigue sin medirse.
- No se aplicó el protocolo completo (5 minutos estabilizado, cinco repeticiones, arranque en frío).

```sh
scripts/native-perf.ps1 -Exe <ruta al boetos.exe release> -SampleSeconds 60
scripts/native-perf.ps1 ... -LazyPanel
scripts/native-perf.ps1 ... -TrayOnly
```

## Disponibilidad local verificada

Verificada el 2026-12-17 en el equipo Windows de desarrollo (tabla de equipos en [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md)):

| Herramienta | Versión |
|---|---|
| Node | v24.21.0 |
| npm | 11.19.0 |
| cargo / rustc / rustup | 1.100.0 / 1.100.0 / 1.29.3 |
| Git | 2.54.0.windows.1 |
| Python (verificación de YAML y scripts) | 3.14.5 (PyYAML 6.0.3) |

**No hay equipo macOS local**: M1–M12 en macOS y la columna macOS del checklist quedan pendientes hasta contar con un equipo identificado. El procedimiento de macOS queda definido en [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md) para ejecutarlo entonces.

Verificaciones adicionales del 2026-12-17 sobre el scaffold vigente: `npm run check` y `npm run build` pasan; el bundle real, medido con el script de CI, da 71,7 KiB (avatar) y 88,2 KiB (panel) —valores de referencia para acordar presupuestos, no un presupuesto. El 2026-12-18, con el panel ya conectado al flujo persistido de tareas, el mismo script dio 72,3 KiB (avatar) y 100,5 KiB (panel); al sumar el flujo de revisión y la localización, el panel llegó a 136,1 KiB y el avatar siguió en 72,3 KiB. El estado Rust estaba en construcción al momento de la verificación: `cargo fmt --all --check` reportaba diferencias por formatear y `Cargo.lock` aún no incluía las dependencias de los crates nuevos, lo que bloquea localmente los pasos con `--locked` (clippy, test, contrato IPC, runner grabado, build release). Se ejecutan en CI cuando el lockfile y el formateo queden finalizados; si algo falla, se registra la causa y queda pendiente.

## Supuestos

- Layout fijo raíz: proyecto npm y workspace Cargo en la raíz (`src-tauri`, `crates/boetos-tasks`, `crates/boetos-review`, `crates/boetos-provider`; `frontendDist ../dist`), instalando con `npm ci` y compilando con `cargo --locked`, igual que CI.
- El simulador de estados y etapas y el ejecutor simulado del primer incremento estarán disponibles para M2, M6, M8, M9 y M11; sin ellos, esos escenarios quedan pendientes y se registra la causa.
- La medición de arranque en frío (M4) usa reinicio del equipo cuando sea posible; de lo contrario se registra la condición real usada.
- Versiones fijadas por el scaffold y leídas por CI: `.node-version` (24.21.0) y `rust-toolchain.toml` (1.100.0, con clippy y rustfmt). El workflow no pisa el toolchain: setup-rust-toolchain usa el canal del archivo.

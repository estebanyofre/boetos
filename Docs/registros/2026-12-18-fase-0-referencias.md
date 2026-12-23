# Referencias de la fase 0 — Windows — 2026-12-17 y 2026-12-18

Valores de pasadas cortas, sin el protocolo completo de [Medición local fase 0](../LOCAL_MEASUREMENT_PHASE_0.md). Son un registro de ese momento: no son presupuestos ni describen la versión actual.

## Núcleo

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

## CPU y memoria del árbol de procesos en Windows (2026-12-18, release)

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

## Herramientas y bundle

Verificada el 2026-12-17 en el equipo Windows de desarrollo (tabla de equipos en [Pruebas gráficas locales](../LOCAL_GRAPHICAL_TESTING.md)):

| Herramienta | Versión |
|---|---|
| Node | v24.21.0 |
| npm | 11.19.0 |
| cargo / rustc / rustup | 1.100.0 / 1.100.0 / 1.29.3 |
| Git | 2.54.0.windows.1 |
| Python (verificación de YAML y scripts) | 3.14.5 (PyYAML 6.0.3) |

**No hay equipo macOS local**: M1–M12 en macOS y la columna macOS del checklist quedan pendientes hasta contar con un equipo identificado. El procedimiento de macOS queda definido en [Pruebas gráficas locales](../LOCAL_GRAPHICAL_TESTING.md) para ejecutarlo entonces.

Verificaciones adicionales del 2026-12-17 sobre el scaffold vigente: `npm run check` y `npm run build` pasan; el bundle real, medido con el script de CI, da 71,7 KiB (avatar) y 88,2 KiB (panel) —valores de referencia para acordar presupuestos, no un presupuesto. El 2026-12-18, con el panel ya conectado al flujo persistido de tareas, el mismo script dio 72,3 KiB (avatar) y 100,5 KiB (panel); al sumar el flujo de revisión y la localización, el panel llegó a 136,1 KiB y el avatar siguió en 72,3 KiB. El estado Rust estaba en construcción al momento de la verificación: `cargo fmt --all --check` reportaba diferencias por formatear y `Cargo.lock` aún no incluía las dependencias de los crates nuevos, lo que bloquea localmente los pasos con `--locked` (clippy, test, contrato IPC, runner grabado, build release). Se ejecutan en CI cuando el lockfile y el formateo queden finalizados; si algo falla, se registra la causa y queda pendiente.

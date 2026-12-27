# Medición local fase 0 (PERF-01)

Objetivo: medir las hipótesis de [Rendimiento](PERFORMANCE.md) en equipos identificados para (a) adjuntar mediciones a [ADR-0001](adr/0001-shell-de-escritorio.md) cuando se pida su aceptación y completar las que [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md) dejó como seguimiento, y (b) acordar con datos los presupuestos que PERF-02 convertirá en controles de CI. **Este documento no acepta ADR ni fija presupuestos**: registra mediciones y deja las decisiones al flujo de ADR y al acuerdo de presupuestos.

Las pruebas visuales y de foco que acompañan cada sesión están en [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md).

## Principios (del protocolo de Rendimiento)

- Builds release en equipos identificados (SO y versión, CPU, RAM, escala de pantalla y monitores).
- Escenarios definidos y repetidos **cinco o más veces**; para latencias, reportar **mediana y p95**.
- Condiciones idénticas entre repeticiones: misma escala y tema, movimiento reducido desactivado (salvo que se mida), apps ajenas cerradas, equipo conectado a la corriente, sin perfilador activo mientras se mide.
- Registrar **qué herramienta y qué columna exacta** produjo cada valor.
- Si un escenario no cumple su hipótesis: perfilar, corregir y repetir en idénticas condiciones antes de proponer cambiar de renderer (ADR-0001).

## Preparación de cada sesión

1. Compilar en release con la misma receta que CI ([ci.yml](../.github/workflows/ci.yml)): `npm run build` (corre `check` y `vite build`; salida en `dist/`) y `cargo build --release --workspace --locked --features boetos/custom-protocol` en la raíz (empaqueta el frontend de `dist/`). Anotar commit SHA y comandos exactos.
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
| M12 | Bundle por ventana | informe del build: CI ([ci.yml](../.github/workflows/ci.yml)) o local: `node .github/workflows/scripts/check-bundle-size.mjs --dist <dist> --entries avatar,panel,workflows` | informe; presupuesto se fija con estos datos |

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

1. Completar el registro y adjuntar su resumen a la propuesta de ADR-0001 al solicitar su aceptación; lo del avatar queda en `registros/` como seguimiento de ADR-0002. El estado de los ADR no cambia en este paso.
2. Con las mediciones, **acordar** los presupuestos pendientes de [Rendimiento](PERFORMANCE.md): bundle por ventana, arranque (M4) y los que falten.
3. Crear `.github/workflows/bundle-budgets.json` con `{ "avatar": <KiB>, "panel": <KiB>, "workflows": <KiB> }`. Desde entonces, [ci.yml](../.github/workflows/ci.yml) advierte al superar el presupuesto y **bloquea** al superar presupuesto + 5 %.
4. Los benchmarks del núcleo (`crates/boetos-tasks/benchmarks/perf_02.rs`) y el arranque headless (`cargo run --locked -p boetos-tasks --example headless_startup -- 20`; acepta ≥ 5 muestras) ya existen: medirlos localmente y registrar los valores en la plantilla. Se agregan a CI cuando haya presupuesto acordado y baseline de regresión (umbral > 10 % de PERF-02); el control completo llega con el MVP según [Plan de desarrollo](DEVELOPMENT_PLAN.md).
5. Las mediciones de UI y memoria por SO se registran manualmente en cada entrega hasta disponer de equipos de CI con sesión gráfica.

Primeros valores medidos, de pasadas cortas y sin valor de umbral: [referencias de la fase 0](registros/2026-12-18-fase-0-referencias.md).

## Supuestos

- Layout fijo raíz: proyecto npm y workspace Cargo en la raíz (`src-tauri` y `crates/*`; `frontendDist ../dist`), instalando con `npm ci` y compilando con `cargo --locked`, igual que CI.
- El simulador de estados y etapas y el ejecutor simulado del primer incremento estarán disponibles para M2, M6, M8, M9 y M11; sin ellos, esos escenarios quedan pendientes y se registra la causa.
- La medición de arranque en frío (M4) usa reinicio del equipo cuando sea posible; de lo contrario se registra la condición real usada.
- Versiones fijadas por el scaffold y leídas por CI: `.node-version` (24.21.0) y `rust-toolchain.toml` (1.100.0, con clippy y rustfmt). El workflow no pisa el toolchain: setup-rust-toolchain usa el canal del archivo.

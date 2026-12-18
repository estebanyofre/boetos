# Boetos

Asistente de escritorio («Dejá, yo me encargo»): avatar 2D + panel sobre Tauri 2, monolito modular Rust con frontend Svelte/TypeScript. Nombre anterior: «Brújula» (todavía aparece en títulos de docs y del glosario).

## Estado y fuentes de verdad

- Implementación inicial en curso (fase 0: prototipo visual). Índice de la especificación vigente: [Docs/README.md](Docs/README.md); donde la investigación original u otro documento contradiga el índice o el código, prevalece lo verificable. Terminología del dominio: [GLOSSARY.md](GLOSSARY.md).
- La estructura real difiere del árbol «a crear» de [Docs/ARCHITECTURE.md](Docs/ARCHITECTURE.md): la raíz del repo es el proyecto npm (entradas `avatar.html` y `panel.html`), y el dominio vive en tres crates (`boetos-tasks`, `boetos-review`, `boetos-provider`), no en `crates/brujula-core`.
- Para implementar, seguí el primer incremento de [Docs/DEVELOPMENT_PLAN.md](Docs/DEVELOPMENT_PLAN.md): prototipo visual y pruebas nativas en Windows y macOS antes del flujo de tareas.
- Toolchains fijados: Node 24 (`.node-version`) y Rust 1.100.0 con clippy y rustfmt (`rust-toolchain.toml`). No subir de canal.
- ADR-0001/0002/0003 siguen «Propuesta»: se aceptan al cerrar la fase 0 con mediciones adjuntas. Un ADR aceptado no se edita; se reemplaza con uno nuevo ([Docs/adr/README.md](Docs/adr/README.md)).

## Flujo de trabajo (TK y ramas)

- Todo desarrollo (feature, arreglo o refactor) necesita un TK: un issue en GitHub creado ANTES de escribir código, con la estructura de abajo (`.github/ISSUE_TEMPLATE/tk.md` la precarga al crearlo; los issues en blanco están deshabilitados). La rama de trabajo se llama `tk/<número>-<resumen>` y cada commit referencia el TK (`(#N)`); «Closes #N» en un commit que llega a `main` lo cierra.
- Crear un TK NO implica implementarlo: al crearlo queda como trabajo planificado y no se escribe código para ese TK hasta que se indique explícitamente («implementá el TK #N»). Pedir la creación de uno o más TKs no autoriza a empezar ninguna implementación.
- CI/CD solo en `main` y `develop`: ci.yml corre para pushes a esas ramas y PRs que las apuntan (más corridas manuales con `workflow_dispatch`). Las ramas `tk/*` no disparan CI: la validación ahí es local, con el espejo de comandos de la sección siguiente.
- Estructura obligatoria de un TK:
  1. **Problema** — qué está roto o qué falta, y su impacto.
  2. **Reproducción** — pasos exactos, entorno y esperado vs. obtenido («N/A» en features).
  3. **Criterios de aceptación** — lista verificable que define «terminado».
  4. **Plan** — enfoque de arreglo o implementación, archivos/módulos tocados y decisiones de diseño.
  5. **Unit tests** — pruebas nuevas a crear y existentes a correr, con el comando exacto.
  6. **Pruebas manuales** — procedimiento paso a paso para lo que el CI no cubre (UI, foco, gestos), por plataforma y con la evidencia esperada según [Docs/LOCAL_GRAPHICAL_TESTING.md](Docs/LOCAL_GRAPHICAL_TESTING.md).

## Comandos (espejo de [.github/workflows/ci.yml](.github/workflows/ci.yml))

- `npm ci` (nunca instalar sin lock); `npm run check` (svelte-check); `npm run build` (check + `vite build` → `dist/`).
- `npm run test:e2e`: pruebas de navegador del frontend (avatar, panel y galería con IPC simulado). Corre `python -I tests/e2e/frontend_smoke.py` con Playwright sobre Edge en modo headless; requiere `npm run build` previo y el paquete Python `playwright`. Todavía no corre en CI.
- `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo test --workspace --locked`; `cargo build --release --workspace --locked`.
- Orden: el frontend corre antes que Rust porque `tauri-build` exige que exista `frontendDist` (`../dist`). Si no hay `dist/`, buildeá el frontend primero.
- Los comandos cargo que resuelven dependencias llevan `--locked`: un `Cargo.lock` desactualizado falla el CI a propósito (no se resuelve contra la red).
- Un solo paquete o prueba: `cargo test -p boetos-tasks --test migrations --locked`, `cargo run --locked -p boetos --bin export_ipc`.
- Evaluación con respuestas grabadas (sin red ni claves): `cargo run --locked -p boetos-review --bin review-evals`; si existe `crates/boetos-review/evals/baseline.json`, una regresión contra esa línea base bloquea el CI. El canal completo (preparación, streaming, validación, reparación, consolidación) se repite con `cargo run --locked -p boetos-provider --bin real-evals -- --replay`. La evaluación con proveedor real es `real-evals -- --i-accept-billing --model <id> --context-window <tokens>` con la clave en `BOETOS_EVAL_API_KEY`: es facturable y sólo se corre a mano.

## Contrato IPC generado

- Fuente única: `src-tauri/src/contract.rs` (ts-rs). Regenerar con `cargo run --locked -p boetos --bin export_ipc` → `src/shared/ipc.generated.ts`; no editar el archivo generado a mano (el CI verifica el drift con `-- --check`). Los tipos de tareas se generan con `cargo run --locked -p boetos-tasks --bin export-types -- src/shared/task-ipc` (directorio exclusivo de generados, incluida su subcarpeta `serde_json/`); el CI verifica el drift con `-- --check src/shared/task-ipc`.
- Protocolo de eventos: suscribirse a `task_activity` y `task_activity_resync` ANTES de pedir el snapshot (`get_activity`); ante un salto de secuencia, pedir el snapshot de nuevo. Los fragmentos de `stream` son efímeros.

## Desarrollo local

- Dev con recarga: `npm run dev` (Vite fijo en el puerto 1420, `strictPort`) + `cargo run` desde `src-tauri/`. Ojo: `src-tauri/README.md` menciona `npm run tauri dev`, pero ese script no existe en `package.json`.
- El shell es de instancia única (`tauri-plugin-single-instance`): cerrá instancias previas antes de cada prueba.
- Variables para escenarios del prototipo: `BOETOS_PANEL_SHORTCUT` y `BOETOS_MOVE_SHORTCUT` (atajos; por defecto `Ctrl+Mayús+Espacio` / `⌘+Mayús+Espacio`), `BOETOS_LAZY_PANEL=1` (panel diferido), `BOETOS_TRAY_ONLY=1` (avatar oculto).
- Las pruebas visuales, de foco y de gesto son manuales por plataforma (el CI no tiene sesión gráfica): procedimiento y política de evidencia en [Docs/LOCAL_GRAPHICAL_TESTING.md](Docs/LOCAL_GRAPHICAL_TESTING.md); medición PERF-01 en [Docs/LOCAL_MEASUREMENT_PHASE_0.md](Docs/LOCAL_MEASUREMENT_PHASE_0.md) con `scripts/summarize-latency.ps1`.

## Arquitectura que no se deduce de los archivos

- El dominio es código puro (sin Tauri, Tokio ni SQLite); dominio y adaptadores conviven por módulos dentro de cada crate (p. ej. `boetos-tasks`: `domain.rs`, `sqlite.rs`, `service.rs`) y `src-tauri` compone e inyecta al arrancar.
- Perfiles explícitos: producción (SQLite + credenciales del SO), demo (ejecutor simulado), pruebas (memoria + respuestas grabadas).
- Migraciones SQLite en `crates/boetos-tasks/migrations/`, verificadas por separado; cada prueba usa una base temporal.
- Las ventanas las crea el shell (`windows: []` en `tauri.conf.json`): avatar no activable y click-through. El gesto del avatar pertenece al host (`gesture.rs`, `src-tauri/src/native/`); la UI proyecta la actividad persistida sin controlar el ciclo de vida de las tareas.

## Calidad y rendimiento

- La evaluación con proveedor real es bloqueante para cada release y para cualquier cambio de prompt, modelo o parámetros: [Docs/QUALITY_AND_EVALS.md](Docs/QUALITY_AND_EVALS.md). Para el resto del trabajo, CI usa respuestas grabadas.
- PERF-02: el tamaño de bundle por ventana se informa siempre; solo bloquea si existe `.github/workflows/bundle-budgets.json`. Todavía no hay presupuestos acordados: no inventarlos.

## Documentación (se mantiene junto con el código)

- Al agregar o modificar una función, documentá junto a su declaración por qué existe, qué objetivo cumple, qué espera de cada parámetro (unidades o restricciones cuando correspondan) y qué devuelve o qué efecto produce. Incluí los errores que el llamador deba manejar. Usá el formato del lenguaje (`///` en Rust, JSDoc en TypeScript) y explicá lo que la firma no cuenta.
- Un cambio que invalida lo que dice un doc se hace en el mismo cambio: la tabla de [Docs/README.md](Docs/README.md) mapea cada tema con su documento (arquitectura, calidad, movimiento, DER, seguridad, plan, protocolo de agentes...).
- Término nuevo del dominio → [GLOSSARY.md](GLOSSARY.md). Decisión costosa de revertir → ADR nuevo: copiar la plantilla existente, numerar consecutivo y sumarlo a la tabla de [Docs/adr/README.md](Docs/adr/README.md).
- Evidencia de pruebas gráficas: `Docs/assets/evidencia/fase-0/` (la carpeta se crea al usarla), con fecha/plataforma/SHA en el nombre según LOCAL_GRAPHICAL_TESTING.md.
- `Docs.zip` es un backup manual de Docs/: no es fuente, no lo edites ni lo cites. Ojo: Docs/README.md referencia la investigación original y ese archivo no está en el repo.
- Este archivo también es documentación: si cambian comandos, estructura o toolchains, actualizalo en el mismo cambio.

## rsc-brain

- At the start of a task, call brain_resolve with the output of `git remote get-url origin` (or use the brain "boetos"), then mem_context.
- Search with mem_search before you decide. Save decisions, discoveries and corrections with mem_save as you work.
- Before you finish, close your brain session with mem_session_summary: goal, done, discovered, decided, pending.

`opencode.json` (config MCP de este proyecto) vive solo en esta máquina — excluido del repo vía `.git/info/exclude` — y contiene un token: no commitearlo ni quitar la exclusión.

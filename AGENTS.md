# Boetos

Asistente de escritorio («Dejá, yo me encargo»): avatar 2D + panel sobre Tauri 2, monolito modular Rust con frontend Svelte/TypeScript. Nombre anterior: «Brújula» (queda en el nombre de la investigación original, `proyecto_brujula_investigacion_y_base_de_diseno.md`).

La raíz del repo **es** el proyecto npm (entradas `avatar.html`, `panel.html` y `workflows.html` vía `vite.config.ts`); el shell es `src-tauri` y el dominio vive en cinco crates (`boetos-tasks`, `boetos-review`, `boetos-provider`, `boetos-voice`, `boetos-workflows`). El árbol real, con el rol de cada carpeta, está en [Arquitectura](Docs/ARCHITECTURE.md#estructura).

## Fuentes de verdad

- Índice de la especificación vigente: [Docs/README.md](Docs/README.md). Estado real (qué existe/qué falta): [Docs/IMPLEMENTATION_STATUS.md](Docs/IMPLEMENTATION_STATUS.md); criterios de salida por fase: [Docs/DEVELOPMENT_PLAN.md](Docs/DEVELOPMENT_PLAN.md); términos del dominio: [GLOSSARY.md](GLOSSARY.md). Donde un doc contradiga el código o el CI, prevalece lo verificable.
- Toolchains fijados: Node 24.21.0 (`.node-version`) y Rust 1.100.0 con clippy y rustfmt (`rust-toolchain.toml`); el CI los lee de ahí. No subir de canal ni pisarlos con `stable` (el `engines >=22.12` de `package.json` es solo un piso).
- Estado de cada ADR en [Docs/adr/README.md](Docs/adr/README.md). ADR-0003 está aceptado; ADR-0001 y ADR-0002 siguen en «Propuesta» y se aceptan al cerrar la fase 0, con mediciones adjuntas. Un ADR aceptado no se edita en lo sustancial; se reemplaza con uno nuevo.

## Flujo de trabajo (TK y ramas)

- Todo desarrollo (feature, arreglo o refactor) necesita un TK: issue en GitHub creado **antes** de escribir código, con la plantilla [.github/ISSUE_TEMPLATE/tk.md](.github/ISSUE_TEMPLATE/tk.md) (Problema, Reproducción, Criterios de aceptación, Plan, Unit tests con comando exacto, Pruebas manuales por plataforma; los issues en blanco están deshabilitados). Rama `tk/<número>-<resumen>`; cada commit referencia el TK (`(#N)`); «Closes #N» en un commit que llega a `main` lo cierra.
- Personas externas: reportan con [.github/ISSUE_TEMPLATE/bug.md](.github/ISSUE_TEMPLATE/bug.md) y abren PR a `develop` desde su rama; solo el mantenedor hace push a `main` y `develop` y decide a qué rama va cada PR. Reglas completas en [CONTRIBUTING.md](CONTRIBUTING.md). Un bug aprobado se convierte en TK antes de implementarse.
- Crear un TK **no** implica implementarlo: queda planificado y no se escribe código para ese TK hasta que se pida explícitamente («implementá el TK #N»). Pedir crear TKs no autoriza a empezar ninguna implementación.
- CI de GitHub Actions (`ci.yml`) desactivado en GitHub hasta que una rama pase en verde. Validá localmente con los comandos de abajo. Al rehabilitarlo (`gh workflow enable ci.yml`), `ci.yml` se ejecuta en `main` y `develop` (pushes y PRs que las apuntan) o por `workflow_dispatch`.

## Comandos (espejo de [.github/workflows/ci.yml](.github/workflows/ci.yml))

- `npm ci` (nunca instalar sin lock); `npm run check` (svelte-check); `npm run build` (check + `vite build` → `dist/`). **El frontend va primero**: `tauri-build` exige que exista `frontendDist` (`../dist`); sin `dist/`, buildeá el frontend antes que Rust.
- `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo test --workspace --locked`; `cargo build --release --workspace --locked --features boetos/custom-protocol` (incluye el frontend empaquetado). Los `cargo` que resuelven dependencias llevan `--locked`: un `Cargo.lock` desactualizado debe fallar, no resolverse contra la red.
- Un solo paquete/prueba: `cargo test -p boetos-tasks --test migrations --locked`.
- Instalador MSI (solo Windows, necesita red la primera vez para WiX): `pwsh -File scripts\build-installer.ps1` (`-SkipFrontend` reutiliza `dist/`); deja el `.msi` y su SHA-256 en `installer/` (gitignored). Desde PowerShell, `.\scripts\build-installer.ps1 -Bundles msi, nsis` genera también el NSIS.
- Publicar una versión (solo el mantenedor): subir la versión en `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` y `Cargo.lock`; integrarla en `main`; crear y subir el tag `vX.Y.Z`. [release.yml](.github/workflows/release.yml) corre las pruebas y deja el MSI y el NSIS, sin firmar, en un release **en borrador** que se revisa y publica a mano. Solo Windows; no depende de `ci.yml`. Comprobar las versiones antes del tag: `node .github/workflows/scripts/check-release-tag.mjs vX.Y.Z`.
- Bundle por ventana (PERF-02, siempre se informa; solo bloquea si existe `.github/workflows/bundle-budgets.json`, que hoy no existe — no inventar presupuestos): `node .github/workflows/scripts/check-bundle-size.mjs --dist dist --entries avatar,panel,workflows`.
- Unitarios del frontend (lienzo, estado del chat y de workflows, markdown): `npm run test:unit` (`node --test` sobre `tests/unit/*.test.ts`; `tests/unit/svelte-loader.mjs` compila las runas de los `*.svelte.ts`). Incluye `ipc_contract.test.ts`: comandos declarados, registrados, `build.rs`, capabilities y llamadas de cada ventana tienen que coincidir; una diferencia aceptada se anota ahí con su motivo. También `docs.test.ts` (solo: `npm run check:docs`): enlaces y anclas de los `.md`, documentos citados desde el código, sintaxis de los diagramas Mermaid, tablas y columnas del DER frente a las migraciones y secciones de los dos manuales.
- Cobertura (informativa, sin mínimo): `npm run coverage:unit` deja `frontend.lcov`; la de Rust, `cargo llvm-cov --workspace --locked` (requiere `cargo-llvm-cov` y el componente `llvm-tools`). El job `cobertura` de `ci.yml` sube las dos a Codecov en los push a `main` y `develop`. Qué mide cada una: [Docs/QUALITY_AND_EVALS.md](Docs/QUALITY_AND_EVALS.md#cobertura-del-código).
- Vulnerabilidades conocidas: `npm audit` y `cargo audit` (el CI usa `cargo-audit` 0.23.0).
- E2E de la ventana de workflows sobre la app real (solo Windows): `npm run test:native:workflows` — requiere `npm run build` previo; abre la ventana con el botón del panel y comprueba que carga, se oculta al cerrar y recuerda su geometría. Cierra otras instancias de Boetos.
- Chat en la app real y fluidez (solo Windows): `npm run test:native:chat` — requiere `npm run build` previo; tarjetas de aprobación en inglés (una que sale bien y otra que falla) y tiempos de arranque, atajo, primer texto, cuadros y chat largo, con topes (con `-- --release` mide `target/release/boetos.exe`, ya compilado). CPU y memoria en reposo: `pwsh -File scripts\measure-idle.ps1 -SettleSeconds 300`. No corre si hay otro Boetos abierto y se corta si el destino del chat no es el proveedor local: **ninguna prueba usa el proveedor ni los tokens de la persona**.
- E2E de frontend: `npm run test:e2e` (corre también `tests/e2e/workflows_smoke.py`) — requiere `npm run build` previo y el paquete Python `playwright` (versión en `tests/e2e/requirements.txt`); corre Playwright sobre Edge headless con IPC simulado (sin host nativo). El simulacro rechaza lo que la capability de esa ventana no permite y lo que no sabe contestar (`tests/e2e/ipc_guard.py`).
- E2E nativa (solo Windows): `npm run test:native` — requiere `npm run build` previo; lanza la app real con ventanas reales, proveedor stub local (`127.0.0.1`, sin red ni claves) y datos aislados en un `BOETOS_DATA_DIR` temporal; compila siempre el ejecutable en debug. Con la sesión de Windows bloqueada no puede probar el atajo global y lo informa como omitido. **Ojo: cierra cualquier otra instancia de Boetos abierta** (shell de instancia única).
- Evaluaciones con respuestas grabadas (sin red ni claves, como en CI): `cargo run --locked -p boetos-review --bin review-evals` (con `--baseline crates/boetos-review/evals/baseline.json` si existe, una regresión bloquea) y el canal completo con `cargo run --locked -p boetos-provider --bin real-evals -- --replay`. La evaluación con proveedor real (`real-evals -- --i-accept-billing --model <id> --context-window <tokens>`, clave en `BOETOS_EVAL_API_KEY`) es facturable y solo se corre a mano; es bloqueante para cada release y para cualquier cambio de prompt, modelo o parámetros ([Docs/QUALITY_AND_EVALS.md](Docs/QUALITY_AND_EVALS.md)).

## Contrato IPC generado

- Fuente única shell: `src-tauri/src/contract.rs` (ts-rs). Regenerar (la ruta de salida es **obligatoria**): `cargo run --locked -p boetos --bin export_ipc -- src/shared/ipc.generated.ts`; verificar drift como el CI: `cargo run --locked -p boetos --bin export_ipc -- --check src/shared/ipc.generated.ts`. No editar el generado a mano.
- Tipos de tareas: `cargo run --locked -p boetos-tasks --bin export-types -- src/shared/task-ipc` (directorio exclusivo de generados, incluida su subcarpeta `serde_json/`); drift: `cargo run --locked -p boetos-tasks --bin export-types -- --check src/shared/task-ipc`.
- Tipos de workflows: `cargo run --locked -p boetos-workflows --bin export-types -- src/shared/workflow-ipc` (también directorio exclusivo de generados); drift: `cargo run --locked -p boetos-workflows --bin export-types -- --check src/shared/workflow-ipc`.
- Protocolo de eventos: suscribirse a `task_activity` y `task_activity_resync` **antes** de pedir el snapshot (`get_activity`); ante un salto de secuencia, pedir el snapshot de nuevo. Los fragmentos de `stream` son efímeros.

## Skills del agente de código

No son las skills del producto (ver [GLOSSARY.md](GLOSSARY.md)): son instrucciones para quien programa en este repo.

- Viven en `.agents/skills/` y se versionan con el repo; `skills-lock.json` fija fuente, commit y hash de cada una. Son copias de terceros: no editarlas a mano ni agregar dependencias por su causa.
- Siempre a nivel proyecto: `npx skills add <owner/repo> --skill <nombre> -y --no-gitignore`, `npx skills update` o `npx skills remove <nombre>`; nunca `-g`.
- Antes de agregar una: leer su contenido (tiene que funcionar como `SKILL.md` suelto, sin plugins, scripts ni subagentes de otro harness), licencia explícita, auditorías de skills.sh sin alertas críticas y que no repita una existente. Al agregarla o quitarla, actualizar [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (lo comprueba `tests/unit/licenses.test.ts`).
- Orientan, no mandan: si una skill propone valores o una librería (duraciones, curvas, un motor de animación), prevalecen los docs. `rive` es del proveedor y empuja hacia su motor, y [ADR-0002](Docs/adr/README.md) sigue en propuesta; `better-icons` se usa con `npx` y prefijo `lucide:`, el set de `src/shared/Icon.svelte`.

## Desarrollo local

- Dev con recarga: `npm run dev` (Vite fijo en el puerto 1420, `strictPort`) + `cargo run` desde `src-tauri/`.
- El shell es de instancia única (`tauri-plugin-single-instance`): cerrá instancias previas antes de cada prueba manual.
- Si un build falla con `LNK1104` al abrir `target\debug\build\*\out\*.dll`, no es código ni disco: rust-analyzer (VS Code) deja cargados esos proc-macros y Windows no deja reenlazarlos. Reiniciá el servidor («rust-analyzer: Restart Server»). Para que no repita: `"rust-analyzer.cargo.targetDir": true` en `.vscode/settings.json` (gitignored). Si lo agregás con la ventana abierta, recargala después («Developer: Reload Window»): en esa sesión, un servidor que se reinicia arranca con la configuración anterior y vuelve a cargar de `target\debug`. Los `.dll` que ya tenía cargados quedan retenidos hasta que su servidor de macros se reinicie.
- Variables de escenario (ver `src-tauri/README.md`): `BOETOS_PANEL_SHORTCUT` / `BOETOS_MOVE_SHORTCUT` / `BOETOS_TALK_SHORTCUT` (atajos del panel, de movimiento y de push-to-talk; por defecto, en ese orden, `Ctrl+Mayús+Espacio` / `⌘+Mayús+Espacio`, `Ctrl+Mayús+Alt+Espacio` / `⌘+Mayús+Alt+Espacio` y `Ctrl+Mayús+M` / `⌘+Mayús+M`), `BOETOS_LAZY_PANEL=1` (panel diferido), `BOETOS_TRAY_ONLY=1` (avatar oculto), `BOETOS_LOG=error|warn|info|debug` (nivel del registro, por defecto `info`; el archivo es `<datos>\logs\boetos.log` con rotación de 5 × 2 MiB, también en la consola del depurador, e incluye errores del frontend, el motivo de cada fallo del chat (`orquestación: el modelo falló …`: causa, finish/bloqueo, eventos), pánicos y los tiempos de arranque y de carga de páginas; nunca registrar secretos ni contenido de personas) y `BOETOS_DATA_DIR=<ruta>` (redirige base, ajustes, catálogo y posiciones a esa ruta —creándola— sin tocar el almacén de credenciales del SO; usarla para pruebas aisladas).
- Las pruebas visuales, de foco y de gesto son manuales por plataforma (el CI no tiene sesión gráfica): procedimiento y política de evidencia en [Docs/LOCAL_GRAPHICAL_TESTING.md](Docs/LOCAL_GRAPHICAL_TESTING.md); medición PERF-01 en [Docs/LOCAL_MEASUREMENT_PHASE_0.md](Docs/LOCAL_MEASUREMENT_PHASE_0.md) con `scripts/summarize-latency.ps1`.

## Arquitectura que no se deduce de los archivos

- Las reglas de dominio (`domain.rs`, `repository.rs`) y el crate de calidad no importan Tauri, Tokio ni SQLite; dominio y adaptadores conviven por módulos dentro de cada crate (p. ej. `boetos-tasks`: `domain.rs`, `service.rs` —async sobre Tokio—, `sqlite.rs`, `mcp.rs`) y `src-tauri` compone e inyecta al arrancar. Perfiles explícitos: producción (SQLite + credenciales del SO), demo (ejecutor simulado), pruebas (memoria + respuestas grabadas). Las credenciales viven en el almacén del SO por referencia de proveedor y nunca vuelven a la UI ni a SQLite.
- Migraciones SQLite en `crates/boetos-tasks/migrations/`, verificadas por separado; cada prueba usa una base temporal.
- Los personajes son **temas** (`theme.json` + `character.svg`): integrados en `src-tauri/themes/` y de la persona en `<datos>\themes\` (respeta `BOETOS_DATA_DIR`), validados por `src-tauri/src/themes.rs` ([ADR-0006](Docs/adr/0006-temas-de-personaje.md)). Los colores de la UI van en variables CSS (`--base`, `--aqua`…), nunca en literales, para seguir al tema; los temas de prueba del e2e están en `tests/e2e/frontend_smoke.py`.
- Las ventanas las crea el shell (`windows: []` en `tauri.conf.json`): avatar no activable y click-through. El gesto del avatar pertenece al host (`gesture.rs`, `src-tauri/src/native/`); la UI proyecta la actividad persistida sin controlar el ciclo de vida de las tareas. Detalle por SO de hit-test, foco y tamaños: [src-tauri/README.md](src-tauri/README.md).

## Documentación (se mantiene junto con el código)

- Al agregar o modificar una función, documentá junto a su declaración por qué existe, qué cumple, qué espera de cada parámetro (unidades/restricciones), qué devuelve o produce y qué errores debe manejar el llamador (`///` en Rust, JSDoc en TypeScript): lo que la firma no cuenta.
- Un cambio que invalida un doc se hace en el mismo cambio: la tabla de [Docs/README.md](Docs/README.md) mapea cada tema con su documento. Término nuevo del dominio → [GLOSSARY.md](GLOSSARY.md). Decisión costosa de revertir → ADR nuevo (copiar plantilla, numerar consecutivo, sumar a [Docs/adr/README.md](Docs/adr/README.md)). Si cambian comandos, estructura o toolchains, actualizá este archivo en el mismo cambio.
- Guardá la evidencia gráfica fuera de Git según la [política de evidencia](Docs/LOCAL_GRAPHICAL_TESTING.md#política-de-evidencia).
- `Docs.zip` es un backup manual de `Docs/` (gitignored): no es fuente, no lo edites ni lo cites. Ojo: `Docs/README.md` enlaza la investigación original, pero ese archivo no está en el repo.
- `opencode.json` (config MCP local, con token) está gitignored y excluido vía `.git/info/exclude`: no commitearlo ni quitar la exclusión.

## rsc-brain

- Al empezar: `brain_resolve` con la salida de `git remote get-url origin` (si no devuelve brain vinculado, usá el brain `boetos`), abrir sesión con `mem_session_start` y leer `mem_context` con esa sesión.
- Buscar con `mem_search` antes de decidir; guardar decisiones, descubrimientos y correcciones con `mem_save` (con la sesión abierta) a medida que aparecen.
- Antes de terminar, cerrar con `mem_session_summary`: objetivo, hecho, descubierto, decidido y pendiente.

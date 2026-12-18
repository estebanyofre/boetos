# Pruebas gráficas locales (fase 0)

El CI de compilación ([.github/workflows/ci.yml](../.github/workflows/ci.yml)) cubre tipos, pruebas Rust y tamaño de bundle, pero los runners no tienen sesión gráfica: las pruebas visuales, de foco y del gesto del avatar se ejecutan **manualmente en equipos identificados**, por plataforma. Este documento define ese procedimiento; los valores medidos se registran según [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md).

Base: [Plan de desarrollo](DEVELOPMENT_PLAN.md) primer incremento (puntos 1 y 2), [Arquitectura](ARCHITECTURE.md) (IPC, ventanas y rendimiento), [Movimiento](MOTION.md), [Catálogo de animaciones](ANIMATION_CATALOG.md) y los requisitos UX-01, UX-02, UX-05 y PERF-01 de [Requisitos](REQUIREMENTS.md).

## Alcance

- Aplica al prototipo de la fase 0: bandeja, avatar 2D, atajo, panel y simulador de estados y etapas; ventana no activable, click-through y controlador de gesto nativo en Windows y macOS.
- No aplica a pruebas unitarias ni de contrato (automatizadas en CI) ni a la evaluación de calidad con proveedor ([Calidad](QUALITY_AND_EVALS.md), fase 1 en adelante).

## Política de evidencia

- Toda evidencia indica: fecha, plataforma y versión de SO, equipo (tabla de abajo), escala de pantalla, commit SHA compilado y quién ejecutó.
- Capturas: guardar localmente en `Docs/assets/evidencia/fase-0/` (ignorada por Git) con nombre `<fecha>-<windows|macos>-<caso>-<sha>.png`. Anotar la ubicación en el registro de la prueba.
- Grabaciones de pantalla: **no se versionan**; registrar en el archivo de medición la ubicación externa y, si aplica, su hash.
- Si algo no se probó, se registra como pendiente: no se completa el checklist sin verificación real.

## Humo nativo automatizado (Windows)

`scripts/native-smoke.ps1` cubre lo mínimo que sí se puede comprobar sin una persona frente a la pantalla. Lanza la app, espera a que estén listos el avatar y el panel, comprueba que el arranque no robe el foco, abre el panel con `Ctrl+Mayús+Espacio`, comprueba que recibe el foco, escribe un texto y guarda una captura de cada ventana visible de la app (sólo el contenido de esas ventanas, nunca el escritorio). El informe sale por stdout como JSON.

```powershell
cargo build -p boetos --features custom-protocol --locked   # sin esta feature, la app de depuración busca el servidor de desarrollo
scripts/native-smoke.ps1                                      # -ValidateOnly sólo compila el código nativo
```

No sustituye el checklist: no prueba el gesto con el ratón, el click-through, la bandeja ni la escala en varios monitores. Los resultados de cada corrida se registran en [Estado de la implementación](IMPLEMENTATION_STATUS.md).

## Equipos identificados

| Rol | SO / versión | Equipo | Registrado | Estado |
|---|---|---|---|---|
| Desarrollo y medición Windows | Windows 11 Home (build 26300), 64 bits | AMD Ryzen 7 4800H (8 núcleos / 16 hilos), 31,4 GB RAM | 2026-12-17 | Verificado localmente |
| Desarrollo y medición macOS | pendiente | pendiente: equipo identificado | — | Pendiente |

La escala de pantalla y los monitores usados se registran en cada sesión de medición (plantilla de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md)).

## Ejecutar el prototipo

Manifiestos actuales (verificados el 2026-12-17): proyecto npm en la raíz con scripts `check`/`build` y `package-lock.json`; workspace Cargo en la raíz (`src-tauri`, `crates/boetos-tasks`, `crates/boetos-review`, `crates/boetos-provider`) con `Cargo.lock`; `frontendDist: ../dist` en [src-tauri/tauri.conf.json](../src-tauri/tauri.conf.json). La receta es la misma que usa CI ([.github/workflows/ci.yml](../.github/workflows/ci.yml)):

1. Dependencias: `npm ci` (hay `package-lock.json`).
2. Frontend release: `npm run build` (corre `check` —svelte-check— y `vite build`; salida en `dist/`).
3. App release: `cargo build --release --workspace --locked --features boetos/custom-protocol` en la raíz. `custom-protocol` hace que el ejecutable cargue el frontend empaquetado en lugar de buscar Vite en `localhost:1420`.
4. Desarrollo con recarga: `npm run dev` (Vite en el puerto 1420, el `devUrl` del shell) y el shell con `cargo run` desde `src-tauri/` (aplica `beforeDevCommand` del `tauri.conf.json`). Para lanzar el ejecutable de depuración sin servidor de desarrollo, compilar con `--features custom-protocol`.
5. Instalador: `npm run tauri build` (CLI de Tauri 2.13.1) compila en release y genera el instalador NSIS en Windows, o la app y el DMG en macOS.

Cerrar instancias previas antes de cada prueba: el shell es de instancia única (`tauri-plugin-single-instance`).

## Procedimiento Windows

1. Preparar: compilar (receta de arriba) y anotar commit SHA. Decidir si la sesión es release (medición) o dev (depuración).
2. Escalas: repetir los casos de ventana y gesto con escala 100 %, 125 % y 150 % (Configuración > Sistema > Pantalla > Escala). Si hay varios monitores con escalas distintas, probar cruzando monitores.
3. Bandeja: ícono presente; mostrar/ocultar avatar y salir funcionan.
4. Atajo → panel: abrir el panel con el atajo y escribir de inmediato. Con el panel abierto, repetir (en caliente). La latencia se mide según el escenario M5 de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md).
5. Foco: con otra app activa (un editor), mostrar avatar y panel: el editor conserva el foco; el avatar no se activa al mostrarse ni al pulsarlo (ventana no activable). Escribir en el editor durante la animación y durante el gesto.
6. Click-through: hacer clic sobre zonas transparentes del avatar; el clic debe llegar a la ventana inferior (práctico con un editor visible debajo).
7. Gesto (controlador nativo):
   - clic breve → abre el chat;
   - arrastre → la ventana sigue al cursor sin retraso perceptible;
   - mantener presionado 500 ms → pose «colgado», con balanceo según la velocidad del cursor;
   - soltar tras agarrar o arrastrar → caída y aterrizaje, **sin** abrir el chat;
   - Escape durante el gesto → cancelación;
   - soltar cerca del borde → reposición al área útil con al menos el 60 % visible; posición conservada tras reiniciar.
8. Estados: con el simulador, recorrer `ready`, `thinking`, `executing`, `success` (más `held`, `falling`, `landing` vía gesto) y provocar estados breves: sin parpadeos, respetando histéresis y tiempos mínimos de visualización ([Movimiento](MOTION.md)).
9. Movimiento reducido: activar (Configuración > Accesibilidad > Efectos visuales > Efectos de animación desactivados) y verificar variantes reducidas del catálogo.
10. Temas claro y oscuro: verificar contraste de avatar, panel y bandeja.
11. Frames: DevTools de WebView2 (clic derecho → Inspeccionar) para registrar frames largos (> 50 ms) en reposo y en animación normal (escenario M6).

## Procedimiento macOS

1. Preparar: equipo identificado (tabla de arriba), receta de compilación igual que CI. Fase 0: firma ad-hoc local; Developer ID solo aplica a la distribución (ver [ADR-0001](adr/0001-shell-de-escritorio.md), aún **propuesta**).
2. Escala: pantalla Retina y, si hay monitor externo, escalas distintas; probar cruzando pantallas.
3. Panel no activante (`NSPanel`): con otra app activa, abrir panel y avatar; la app previa conserva el foco. La transparencia requiere `macOSPrivateApi` (excluye Mac App Store; decisión en ADR-0001).
4. Click-through y gesto: mismos casos que Windows (pasos 6–8), incluido Escape y reposición al área útil.
5. Frames y CPU: Web Inspector de Safari sobre el WebView (frames largos) e Instruments (Time Profiler) cuando haya que perfilar.
6. Movimiento reducido: Accesibilidad > Pantalla > Reducir movimiento.
7. Tema claro/oscuro: Ajustes del Sistema > Apariencia.
8. Capturas y grabaciones: Cmd+Shift+5.

## Checklist por plataforma (fase 0)

Completar solo con verificación real; marcar «pendiente» cuando falte equipo o compilación.

| # | Caso | Windows | macOS |
|---|---|---|---|
| G1 | Bandeja: mostrar/ocultar avatar y salir | | |
| G2 | Atajo abre el panel y acepta texto (caliente y frío) | | |
| G3 | Mostrar avatar y panel no roba el foco de otra app | | |
| G4 | Zonas transparentes del avatar dejan pasar clics | | |
| G5 | Clic breve sobre el avatar abre el chat | | |
| G6 | Arrastre: la ventana sigue al cursor sin retraso | | |
| G7 | «Colgado» a los 500 ms, con balanceo por velocidad | | |
| G8 | Suelta con caída y aterrizaje, sin abrir el chat | | |
| G9 | Escape cancela el gesto | | |
| G10 | Reposición al área útil (≥ 60 % visible); posición conservada tras reiniciar | | |
| G11 | Alternativa sin ratón para mover el avatar (bandeja o atajo) | | |
| G12 | Estados del simulador: transiciones sin parpadeos ni estados breves perdidos | | |
| G13 | Movimiento reducido: variantes aplicadas en avatar y panel | | |
| G14 | Temas claro y oscuro con contraste suficiente | | |
| G15 | Escalas (100/125/150 % en Windows; Retina en macOS) y multi-monitor | | |
| G16 | Sin frames largos (> 50 ms) en reposo ni en animación normal | | |

Si un caso cambia de estado de tarea durante el gesto, el avatar aplica el último estado al aterrizar y el panel se actualiza de inmediato (UX-05).

## Registro

Cada ejecución completa del checklist genera un archivo `Docs/registros/<fecha>-fase-0-<windows|macos>.md` con la plantilla de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md#plantillas-de-registro), incluyendo los casos fallidos o pendientes. Estos registros son el insumo de la revisión de salida de la fase 0 (demo en ambos SO; revisión estética, de foco y de movimiento).

## Supuestos

- Layout fijo raíz: proyecto npm y workspace Cargo en la raíz, con lockfiles comprometidos (`npm ci`; `cargo ... --locked`). Si el layout cambiara, actualizar CI y esta sección.
- El CLI de Tauri no está en las dependencias de desarrollo todavía: los comandos de desarrollo usan Vite + `cargo run` directamente. Si se agrega `tauri` como script, migrar el paso 4 a `npm run tauri dev`.
- El simulador de estados y etapas y el gesto nativo del primer incremento estarán disponibles en el prototipo que este procedimiento prueba.
- No hay equipo macOS identificado todavía: la columna macOS del checklist queda pendiente hasta registrarlo en la tabla de equipos.

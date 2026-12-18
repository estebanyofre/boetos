# Estado de la implementación

Última actualización: 2026-12-18. Este documento dice qué existe, qué se verificó y qué falta, fase por fase del [Plan de desarrollo](DEVELOPMENT_PLAN.md). No reemplaza los criterios de salida del plan: una fase cierra cuando se cumplen.

**Cómo leerlo.** *Verificado* significa que el coordinador ejecutó el comando en el equipo Windows de desarrollo y obtuvo ese resultado. *Reportado* significa que lo informó el subagente que hizo el trabajo y el coordinador todavía no lo volvió a ejecutar. Nada de macOS está verificado: no hay equipo.

## Por fase

| Fase | Estado | Verificado | Falta para cerrar |
|---|---|---|---|
| 0. Prototipo visual | Parcial | Frontend: `npm run check`, `npm run build` y `npm run test:e2e` pasan con IPC simulado. En el humo nativo de Windows, el avatar aparece sin robar el foco y el atajo abre el panel tanto precreado como diferido. Evidencia previa en `assets/evidencia/fase-0/2026-12-18-windows-*.png`. | Foco y escritura inmediata pendientes de verificación manual repetida. Gesto con ratón, click-through, bandeja y escala en varios monitores sin probar nativamente. Prototipo en Rive. Mediciones PERF-01 en ambos sistemas. Todo macOS. ADR-0001 y ADR-0002 siguen en propuesta. |
| 1. Flujo vertical | Hecho, verificado por crate | Pruebas en verde en `boetos-tasks`, `boetos-review` y el host; el runner grabado da 30/30 con línea base. | Corrida única del workspace reportada en verde; repetirla al cerrar la fase 2. |
| 2. MVP instalable | En curso | Golden set de 30 casos y canal completo con respuestas grabadas (`real-evals --replay`), ambos en CI. Host: 30 pruebas, incluida una revisión grabada de punta a punta. Instalador NSIS generado con `npm run tauri build` (4,79 MiB; ejecutable de 16,7 MiB) y el mismo humo nativo pasa sobre el ejecutable release (listo en 1,7 s, atajo a panel en 72 ms). | Instalador sin instalar ni probar en equipo limpio, y sin firma. Flujo con proveedor real sin ejecutar nunca. Vista de revisión, conversaciones y valoraciones probadas sólo con IPC simulado. Presupuestos de PERF-02 acordados. Primera evaluación real y su línea base. |
| 3. Voz y modelos | Empezado | Preset local de Ollama y catálogo de modelos evaluados, con pruebas. | Voz sin empezar: exige equipos reales para medir. Valoraciones e interfaz del catálogo. |
| 4 a 7 | Sin empezar | — | Dependen de cerrar la 2. |

## Qué existe

- **Workspace Cargo** en la raíz: `src-tauri` (shell) y los crates `boetos-tasks`, `boetos-review` y `boetos-provider`. Rust 1.100.0 y Node 24 fijados.
- **Frontend Svelte 5** con dos entradas, `avatar.html` y `panel.html`: avatar SVG por capas con las animaciones MVP, panel con conversaciones, historial, revisión de diffs, ajustes y galería; localizado en español e inglés.
- **Shell:** bandeja, atajo, ventanas no activables, gesto del avatar en el host, credenciales en el almacén del sistema operativo, preferencias en SQLite.
- **Tareas:** ciclo de tarea, intento y etapa con cancelación, límites de tiempo, recuperación y metadatos del intento; preferencias, conversaciones y valoraciones; repositorios en memoria y SQLite con el mismo contrato.
- **Revisión:** preparación del diff, validador, reparación única, borrador legible durante el streaming, referencias resueltas a ruta y líneas; ejecutor con proveedor real y flujo grabado.
- **Evaluación:** golden set versionado, línea base, runner con proveedor real con consentimiento de gasto, juez con rúbrica y exportación de muestra para contraste humano.
- **CI** en `.github/workflows/ci.yml` para Windows y macOS. Nunca se ejecutó en GitHub Actions: el repo no tiene remoto.

## Limitaciones conocidas

- **Foco al abrir el panel en Windows (UX-01):** intermitente en el humo nativo. Sobre `74fcdbe`, una corrida con panel precreado abrió la ventana sin enfocarla. Tras corregir el detector que confundía ventanas ocultas de WebView2 con el panel, tres corridas con panel precreado y tres con panel diferido abrieron el panel y aceptaron texto sin clic. Falta repetir con otra aplicación activa y en varios DPI antes de cerrar el caso.
- **Sin proveedor real:** ninguna revisión se ejecutó todavía contra un modelo real, ni la evaluación ni el juez. Las grabaciones del golden set están escritas a mano: miden preparación, validación y reparación, no la calidad de un modelo. Ningún modelo está certificado en el catálogo.
- **Sin prueba nativa del flujo completo:** iniciar, cancelar y revisar sólo se probaron con IPC simulado en navegador y con pruebas del host.
- **macOS:** el código nativo no se compiló nunca. La compilación cruzada desde Windows se bloquea en `libsqlite3-sys`. Queda abierta una limitación de clic en zonas transparentes que sólo se confirma con una prueba gráfica.
- **Rendimiento:** los números de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md) son referencias de pasadas cortas. No hay presupuestos acordados. El humo nativo no mide memoria ni CPU en reposo.

## Decisiones que necesita el proyecto

1. **Equipo macOS** o CI con macOS para compilar y probar la parte nativa.
2. **Presupuestos de PERF-02** (bundle por ventana, arranque, benchmarks) a partir de mediciones repetidas.
3. **Rive:** crear el personaje en el editor para la comparación, u aceptar SVG + Web Animations API con las mediciones disponibles.
4. **Primera evaluación con proveedor real:** requiere una clave API y consentimiento de gasto; es facturable.
5. **Primer commit y remoto** para que el CI corra de verdad.
6. **Firma de código:** la publicación necesita firma en Windows y firma y notarización en macOS.

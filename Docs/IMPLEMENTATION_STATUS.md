# Estado de la implementación

Última actualización: 2026-12-18. Este documento dice qué existe, qué se verificó y qué falta, fase por fase del [Plan de desarrollo](DEVELOPMENT_PLAN.md). No reemplaza los criterios de salida del plan: una fase cierra cuando se cumplen.

**Cómo leerlo.** *Verificado* significa que se ejecutó el comando en el equipo Windows de desarrollo o que se consultó el resultado correspondiente en GitHub Actions. *Reportado* indica pruebas que todavía no se repitieron localmente. No hay equipo para las pruebas gráficas de macOS.

## Por fase

| Fase | Estado | Verificado | Falta para cerrar |
|---|---|---|---|
| 0. Prototipo visual | Parcial | Frontend: `npm run check`, `npm run build` y `npm run test:e2e` pasan con IPC simulado. En el humo nativo de Windows, el avatar aparece sin robar el foco y el atajo abre el panel tanto precreado como diferido. Evidencia previa en `assets/evidencia/fase-0/2026-12-18-windows-*.png`. | Foco y escritura inmediata pendientes de verificación manual repetida. Gesto con ratón, click-through, bandeja y escala en varios monitores sin probar nativamente. Prototipo en Rive. Mediciones PERF-01 en ambos sistemas. Todo macOS. ADR-0001 y ADR-0002 siguen en propuesta. |
| 1. Flujo vertical | Cerrada en Windows | `cargo test --workspace --locked` pasa en Windows. `review-evals`: 30/30, 0 referencias inventadas y sin regresiones contra la línea base. Prueba nativa de punta a punta en Windows (`npm run test:native`, proveedor simulado local): iniciar, reparación, cancelación y 401; ocultar el panel durante una tarea deja que el intento llegue a `completed` en la base y al reabrir muestra el resultado persistido sin reenviar; tras un reinicio forzado con los mismos datos aislados el historial vuelve idéntico y el resultado guardado sigue consultable. Registro: [2026-12-18-fase-1-windows](registros/2026-12-18-fase-1-windows.md). ADR-0003 aceptado con esa evidencia. | Repetir en macOS cuando haya equipo. |
| 2. MVP instalable | En curso | Golden set de 30 casos y canal completo con respuestas grabadas (`real-evals --replay`). Host: 42 pruebas, incluida una revisión grabada de punta a punta. Instalador NSIS generado con `npm run tauri build` (4,88 MiB); instalado en silencio en un directorio limpio, la app instalada verificó que avatar y panel cargan el frontend empaquetado desde `tauri.localhost`, y la desinstalación silenciosa retiró archivos y registro. El flujo nativo verificó arranque y revisión con el binario release. | Instalador sin instalar ni probar en equipo limpio, y sin firma. Flujo con proveedor real sin ejecutar nunca. Presupuestos de PERF-02 acordados. Primera evaluación real y su línea base. |
| 3. Voz y modelos | Empezado | Preset local de Ollama y catálogo de modelos evaluados, con pruebas. Interfaz de valoraciones 👍/👎 sobre el resultado completado, con marcación del estado activo; la prueba nativa confirmó que la valoración 👍 queda guardada en la base. Interfaz del catálogo en Ajustes: lista los modelos evaluados y copia sus parámetros al formulario, con aviso si el configurado no está certificado (verificado por e2e headless). | Voz sin empezar: exige equipos reales para medir. |
| 4. Delegación supervisada | Adaptador interno para revisiones divididas | En una revisión dividida, cada subtarea recibe solo su grupo del plan confirmado y se ejecuta una por vez: hasta 32 grupos, 120 s por despacho y cancelación inmediata. El coordinador valida cada respuesta antes de consolidar. Las etapas `planning`, `delegating` y `consolidating` se muestran en el panel y en el avatar; el resultado lista las subtareas con sus referencias. Verificado con `cargo test --workspace --locked` y `npm run test:e2e`. | Adaptadores externos y cuentas oficiales, perfiles mixtos, evaluación con proveedor real y aislamiento de herramientas con acceso al disco. |
| 5. Perfiles y catálogo | SQLite (0004 y 0006), IPC exclusivo del panel y pasarela MCP | Ajustes → Perfiles y herramientas permite administrar perfiles, asignar y revocar ítems. Servidores MCP locales permite registrar, descubrir, habilitar, ejecutar manualmente, revocar y consultar las últimas 50 llamadas. El host valida vigencia y modelos con `modelos.json`. Sin modelos evaluados no se habilita el alta de perfiles ni la ejecución. `medium` representa el comportamiento predeterminado. Verificación sin escritorio: `cargo test --locked -p boetos --lib mcp_ipc` con Node local y canal Tauri, `npm run test:e2e` con IPC simulado. | Validación nativa final, certificación de niveles, skills y aislamiento de acciones autónomas. |
| 6. Conectores | Dominio en memoria | Correo/calendario con credencial revocable. Rechaza borradores preaprobados o duplicados; exige aprobación y credencial vigente al enviar. | Adaptadores reales y envío efectivo. |
| 7. Ecosistema | Registro en memoria | Verificación Ed25519 de manifiesto y archivos UTF-8 con claves públicas externas, licencia obligatoria, validación léxica de rutas y baja por id. | Distribución y revocación de claves, formatos y motores, aislamiento efectivo, instalación persistente y prueba con terceros. |

## Qué existe

- **Workspace Cargo** en la raíz: `src-tauri` (shell) y los crates `boetos-tasks`, `boetos-review` y `boetos-provider`. Rust 1.100.0 y Node 24 fijados.
- **Frontend Svelte 5** con dos entradas, `avatar.html` y `panel.html`: avatar SVG por capas con las animaciones MVP, panel con conversaciones, historial, revisión de diffs, ajustes y galería; localizado en español e inglés.
- **Shell:** bandeja, atajo, ventanas no activables, gesto del avatar en el host, credenciales en el almacén del sistema operativo, preferencias en SQLite.
- **Tareas:** ciclo de tarea, intento y etapa con cancelación, límites de tiempo, recuperación y metadatos del intento; preferencias, conversaciones y valoraciones; repositorios en memoria y SQLite con el mismo contrato.
- **Revisión:** preparación del diff, validador, reparación única, borrador legible durante el streaming, referencias resueltas a ruta y líneas; ejecutor con proveedor real y flujo grabado.
- **Evaluación:** golden set versionado, línea base, runner con proveedor real con consentimiento de gasto, juez con rúbrica y exportación de muestra para contraste humano.
- **CI** en `.github/workflows/ci.yml` para Windows y macOS, con [ejecuciones en GitHub Actions](https://github.com/estebanyofre/boetos/actions/workflows/ci.yml?query=branch%3Adevelop).

## Limitaciones conocidas

- **Foco al abrir el panel en Windows (UX-01):** intermitente en el humo nativo. Sobre `74fcdbe`, una corrida con panel precreado abrió la ventana sin enfocarla. Tras corregir el detector que confundía ventanas ocultas de WebView2 con el panel, tres corridas con panel precreado y tres con panel diferido abrieron el panel y aceptaron texto sin clic. Falta repetir con otra aplicación activa y en varios DPI antes de cerrar el caso.
- **Sin proveedor real:** ninguna revisión se ejecutó todavía contra un modelo real, ni la evaluación ni el juez. Las grabaciones del golden set están escritas a mano: miden preparación, validación y reparación, no la calidad de un modelo. Ningún modelo está certificado en el catálogo.
- **Prueba nativa del flujo completo sólo en Windows:** iniciar, ocultar, cancelar y reiniciar se verificaron nativamente con proveedor simulado; falta repetirla en macOS (sin equipo). El flujo con proveedor real sigue sin ejecutarse nunca. Además, tras un cierre a la fuerza el primer relanzamiento puede dejar el panel en blanco (WebView2 se engancha al proceso moribundo de la instancia anterior); el siguiente arranque sale limpio y la prueba reintenta (registro de fase 1).
- **macOS:** GitHub Actions ejecuta los pasos de compilación y verificación. Queda pendiente la demo gráfica, incluida la prueba de clic en zonas transparentes, en un equipo identificado.
- **Rendimiento:** los números de [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md) son referencias de pasadas cortas. No hay presupuestos acordados. El humo nativo no mide memoria ni CPU en reposo.

## Decisiones que necesita el proyecto

1. **Equipo macOS** para probar la parte gráfica nativa y medir el rendimiento.
2. **Presupuestos de PERF-02** (bundle por ventana, arranque, benchmarks) a partir de mediciones repetidas.
3. **Rive:** crear el personaje en el editor para la comparación, u aceptar SVG + Web Animations API con las mediciones disponibles.
4. **Primera evaluación con proveedor real:** requiere una clave API y consentimiento de gasto; es facturable.
5. **Firma de código:** la publicación necesita firma en Windows y firma y notarización en macOS.

## Conversación con proveedor (TK #1)

- Existe: `boetos-provider` lista modelos desde la conexión real (OpenAI, compatibles, Ollama, Gemini) y conversa con streaming; `chat_ipc` (solo panel) guarda familia/URL/modelo en la sección `chat` de las preferencias y la clave en el almacén del SO, y responde en la conversación inyectando las skills asignadas al perfil rápido (migración 0007, solo instrucciones). Ajustes muestra el formulario con el listado de modelos. Verificado con servidor HTTP falso y e2e headless con IPC simulado.
- Falta: probar contra proveedores reales, OAuth (requiere client IDs), UI para instalar/asignar skills, ejecución autónoma de herramientas y voz.

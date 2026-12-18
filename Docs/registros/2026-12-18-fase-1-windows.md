# Verificación de fase 1 — Windows — 2026-12-18

- Equipo: AMD Ryzen 7 4800H (8 núcleos / 16 hilos), 31,4 GiB RAM; Windows 11 Home, build 26300.
- Escala efectiva 125 %. No se recorrieron otros DPI ni monitores.
- Ejecutó: agente OpenCode (subagente del coordinador para el TK #1) en el equipo de desarrollo.
- Binario probado: commit `e03cf7f` (perfil debug, `npm run build` + `cargo build -p boetos --features custom-protocol --locked`). Los commits siguientes (`fa5e931`, `d094c1e`) sólo cambian CI y documentación: no afectan al binario.
- Herramienta: `npm run test:native` (`tests/e2e/native_flow.py`) con datos aislados en `%TEMP%\opencode\boetos-native\datos` (la prueba borra y recrea la carpeta en cada corrida) y proveedor simulado en `127.0.0.1` (`tests/e2e/stub_provider.py`). Sin red externa, sin claves y sin tocar los datos reales.
- Corridas: dos verdes consecutivas (18 verificaciones: 17 PASS + 1 OMIT) tras tres corridas de desarrollo que documentaron los hallazgos de «Observaciones».

Criterio de salida implicado: «Iniciar, ocultar, cancelar y reiniciar sin desincronizar UI e historial».

## Resultados

| Caso | Comprobación | Resultado |
|---|---|---|
| Iniciar | Ajustes con el proveedor stub; revisión completa: 1 pedido, sin `response_format`, resultado con referencias navegables | PASS |
| Reparación | 2 pedidos (el 2.º con `repair`); la verificación informa «Se pidió una reparación de formato» | PASS |
| Cancelar | Modo lento: cancela durante el borrador; queda «Cancelado», sin resultado y con un solo pedido | PASS |
| Credencial | HTTP 401 → «Falta la clave del proveedor» y acción hacia ajustes | PASS |
| Ocultar durante tarea | El botón × del encabezado oculta la ventana (comprobado con `IsWindowVisible`); el intento llega a `completed` en `tasks.sqlite3` con la ventana oculta (intentos completados 2 → 3) | PASS |
| Reabrir | `Ctrl+Mayús+Espacio` vuelve a mostrar el panel: estado «Completado», resultado persistido visible, un solo pedido al proveedor (sin reenvío) y la tarea listada en el historial | PASS |
| Historial tras reiniciar | `taskkill /F` del árbol y relanzamiento con el mismo `BOETOS_DATA_DIR`: la lista del historial es idéntica antes y después (5 tareas con sus estados) y el resultado guardado de la tarea oculta sigue consultable con estado «Completado» | PASS |
| Valoración 👍 | OMIT: `panel:feedback-up` no existe todavía en el frontend; el paso se omite sin bloquear y queda registrado | OMIT |

El resumen JSON completo de cada corrida queda en `%TEMP%\opencode\boetos-native\resumen.json` (no se versiona).

## Repetición con la interfaz de valoraciones (commit `aeb2b9b`)

Binario debug con `custom-protocol` sobre el árbol que incluye los botones 👍/👎 del resultado completado. Una corrida verde completa: **18 PASS, `missing_testids: []`**, con `feedback_saved: ratings=['up']` (la valoración quedó en la base). El resto de casos repitió los resultados de arriba, incluido el historial idéntico tras reiniciar. Nota: los dos primeros relanzamientos tras el cierre forzado dejaron el panel en `about:blank` (ver observación 1); el tercero salió limpio y la prueba lo absorbió reintentando.

## Evidencia local (fuera de Git, según la política de evidencia)

- `Docs/assets/evidencia/fase-1/2026-12-18-windows-fase1-panel-reabierto-e03cf7f.png` — panel reabierto tras la tarea completada con la ventana oculta: el historial lista «Revisión con el panel oculto / Completado» y el resultado con referencias.
- `Docs/assets/evidencia/fase-1/2026-12-18-windows-fase1-historial-reinicio-e03cf7f.png` — tras el reinicio forzado: historial idéntico y el resultado guardado consultado.

## Observaciones

1. **Panel en blanco al relanzar tras un cierre a la fuerza:** en las corridas con la interfaz en uso (panel visible y sesión CDP activa), el primer arranque después del `taskkill /F` dejó el panel en `about:blank` — el WebView2 nuevo se engancha al proceso WebView2 moribundo de la instancia anterior aunque su puerto de depuración ya no responda — mientras el avatar sí navegó. El arranque siguiente, con el perfil libre, salió limpio (en una corrida hicieron falta tres intentos). La prueba lo absorbe esperando a que el puerto CDP de la instancia muerta deje de responder y reintentando hasta tres veces. Exposición real acotada: el apagado ordinario es graceful (`ExitRequested` → cierre de tareas → salida); el caso forzado equivale a un accidente seguido de relanzamiento inmediato. Queda para el coordinador decidir si el shell mitiga el arranque con el perfil WebView2 ocupado.
2. **Consola cp1252:** un detalle de verificación con caracteres fuera de cp1252 (p. ej. `→`) cortaba la impresión y marcaba el paso como fallido. El script reconfigura stdout/stderr a UTF-8 con reemplazo.
3. **Datos entre corridas:** la carpeta de datos aislados ahora se recrea en cada corrida; antes arrastraba tareas de ejecuciones previas y la comparación de historial podía tapar una pérdida vieja.
4. **Valoraciones:** la interfaz (`panel:feedback-up`) sigue pendiente en el frontend; su verificación nativa queda lista en el script para cuando exista.

## Falta para cerrar fase 1

- Confirmar la matriz de CI y decidir el ADR-0003 (resto del checklist en [Estado de la implementación](../IMPLEMENTATION_STATUS.md)).
- Repetir esta verificación en macOS cuando haya equipo identificado.

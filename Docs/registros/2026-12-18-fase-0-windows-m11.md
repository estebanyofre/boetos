# PERF-01 (M11) — panel precreado frente a bajo demanda en Windows

- Fecha: 2026-12-18. Ejecutó: agente OpenCode. Windows 11 Home, build 26300, AMD Ryzen 7 4800H, 31,4 GiB RAM, WebView2 `159.0.4402.55`. Monitor principal al 125 %, secundario al 100 %.
- Build release: `npm run build` y `cargo build --release --workspace --locked --features boetos/custom-protocol`. El código de la app corresponde a `9953d08fdd7963a78e3dfc6a1250edb8497c8e40`; la receta se incorporó en `d483ed7`. Se comprobó que las dos páginas cargaban desde `tauri.localhost`.
- Comparación preliminar: cinco primeras aperturas por variante, alternando el orden por par y usando un proceso y `BOETOS_DATA_DIR` nuevos en cada ejecución. En reposo, el panel precreado estaba oculto y el panel bajo demanda no existía. Se dejaron **5 s** de estabilización. Esto no sustituye los 5 min del protocolo formal.
- Latencia: `Stopwatch` desde el envío de `Ctrl+Mayús+Espacio` hasta detectar el foco del campo Diff mediante UI Automation. Luego se envió una `e` sin clic y se registró el primer momento en que UI Automation leyó ese valor. La observación de texto incluye el tiempo de inyección y consulta; no es la marca interna de M5.
- Memoria: *working set privado* agregado del proceso Boetos y sus descendientes, vía `GetProcessMemoryInfo` (`PrivateWorkingSet`, convertido a MiB). Dos muestras separadas por un segundo por ejecución, antes de abrir y, tras confirmar el texto, empezando tres segundos después de la apertura. Mediana aritmética de las dos muestras centrales si el total es par; p95 por rango más próximo superior.

| Métrica | n por variante | Precreado · mediana | Precreado · p95 | Bajo demanda · mediana | Bajo demanda · p95 |
|---|---:|---:|---:|---:|---:|
| Atajo → foco de Diff (ms) | 5 | 60,10 | 99,06 | 247,01 | 271,43 |
| Atajo → texto observado en Diff (ms) | 5 | 87,81 | 138,01 | 278,84 | 311,02 |
| Memoria privada antes de abrir (MiB) | 10 | 119,90 | 121,31 | 90,41 | 93,75 |
| Memoria privada con el panel abierto (MiB) | 10 | 121,27 | 122,86 | 115,64 | 118,89 |

Las diez aperturas aceptaron texto sin clic. En esta corrida corta, precargar el panel redujo el p95 observado hasta el texto en **173,01 ms**, a cambio de **29,49 MiB** adicionales de mediana antes de abrirlo. Con cinco repeticiones por variante, el p95 de latencia corresponde al valor máximo observado.

La primera corrida release, sin `custom-protocol`, llegó a mostrar ventanas que buscaban `localhost:1420` y nunca expuso el campo Diff. Esas muestras se excluyeron. Datos de la corrida válida: `%LOCALAPPDATA%\Temp\opencode\boetos-panel-perf-d483ed7-corta\samples.jsonl`. Queda pendiente repetir con los tiempos y la instrumentación de M5, y realizar la comparación en macOS.

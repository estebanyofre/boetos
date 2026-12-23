# Fluidez del chat en Windows (TK #104)

- Fecha: 2026-12-23. Windows 11 Home 10.0.26300, AMD Ryzen 7 4800H, 32 GB.
- Herramienta: `npm run test:native:chat` (`tests/e2e/native_chat.py`), app real con datos aislados y proveedor falso en `127.0.0.1`. Ejecutable de depuración, frontend de producción, con el puerto de depuración de WebView2 abierto.
- Dos corridas por variante. No cumple el protocolo de [Rendimiento](../PERFORMANCE.md#protocolo-de-medición) (pide builds release): sirve para encontrar trabas y comparar en las mismas condiciones.

| Medida (ms) | Antes | Después | Hipótesis |
|---|---|---|---|
| Abrir un chat de 200 mensajes | 626–693 | 94–112 | — |
| Atajo → campo del chat con foco, p95 de 10 | 79–186 | 71–73 | < 150 |
| Enviar → primer texto | 61–64 | 58–60 | < 1000 |
| Respuesta de 25.000 caracteres: cuadros de más de 50 ms | 1 de unos 660 | 1 de unos 700 | ninguno |
| La misma, en el chat largo: cuadro más lento | 90–111 | 83–97 | 50 |
| Escribir en el chat largo: cuadro más lento | 7–14 | 7 | 50 |
| Subir hasta el primer mensaje: cuadro más lento | — | 139 | — |
| Proceso → panel cargado | 1274–1981 | 982–1010 | registrar |

**Qué cambió.** Al abrir un chat se dibujaban todos sus mensajes de una vez. Ahora se dibujan los últimos 30 y los anteriores se suman de a 30 al subir. El arranque también carga el último chat, pero en estas corridas ese chat estaba vacío: su diferencia es variación entre corridas, no una mejora.

**Lo que queda.** Un cuadro largo al terminar una respuesta extensa y otro al sumar cada tanda anterior. Sin medir: ejecutable release, CPU y memoria en reposo, avatar, macOS.

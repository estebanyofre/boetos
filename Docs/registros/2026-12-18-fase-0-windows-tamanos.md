# Fase 0 — tamaños del avatar en Windows — 2026-12-18

- Ejecutó: agente OpenCode; Windows 11 Home, build 26300, AMD Ryzen 7 4800H, 31,4 GiB RAM.
- SHA: `ea7cd46a49ab0d6fc69c8f6947877b95b993310d`. Debug: `cargo build -p boetos --bin boetos --features custom-protocol --locked`.
- Dos corridas con perfiles nuevos separados (`BOETOS_DATA_DIR`). El avatar reportó 120 DPI (125 %) durante ambas.
- Método: clic derecho sobre el icono de Boetos en la bandeja real de Windows; selección del preset en «Tamaño del avatar». Se leyó la marca de cada opción con `GetMenuState` y se midió el área cliente del avatar con `GetClientRect`, en píxeles físicos. Se cerró mediante «Salir de Boetos» y se volvió a iniciar con el mismo perfil.

| Paso | Medida en ambas corridas | Marca comprobada |
|---|---:|---|
| Arrancar con un perfil nuevo | 166 × 160 px | 50 % |
| Elegir 25 % | 80 × 80 px | 25 % al reabrir el menú |
| Elegir 50 % | 160 × 160 px | 50 % al reabrir el menú |
| Elegir 100 % | 320 × 320 px | 100 % al reabrir el menú |
| Elegir 75 % | 240 × 240 px | 75 % tras salir y reiniciar |
| Reiniciar con el mismo perfil | 240 × 240 px | 75 % |

El 50 % predeterminado se confirmó por la marca y la altura esperada. En ambas corridas el ancho inicial fue 6 px mayor que el de seleccionar 50 % desde el menú; la causa y el efecto visual de esa diferencia no se verificaron en esta prueba.

Salida JSON de la segunda corrida fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-tray-ea7cd46.json`. Se verificó la persistencia del preset 75 % al salir normalmente. No se comprobó el cambio de monitor, la misma secuencia a 150 % ni la persistencia de cada preset por separado.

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

El 50 % predeterminado se confirmó por la marca y la altura esperada. En ambas corridas el ancho inicial fue 6 px mayor que el de seleccionar 50 % desde el menú; véase el diagnóstico debajo.

Salida JSON de la segunda corrida fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-tray-ea7cd46.json`. Se verificó la persistencia del preset 75 % al salir normalmente. No se comprobó el cambio de monitor, la misma secuencia a 150 % ni la persistencia de cada preset por separado.

## Diagnóstico del ancho inicial al 125 %

Repetición aislada sobre `6737e38513b33f8adcca67a27fa708ad826b8238`, mismo equipo y build debug. Se seleccionó 50 % directamente desde el 50 % de arranque, sin pasar por otro preset. Se midieron el HWND con Win32 y el SVG real en WebView2 por CDP local.

| Medida | Al arrancar | Tras elegir 50 % | Tras reiniciar |
|---|---:|---:|---:|
| Cliente y rectángulo exterior (px físicos) | 166 × 160 | 160 × 160 | 166 × 160 |
| `GetSystemMetricsForDpi(SM_CXMINTRACK, 120)` | 166 px | 166 px | 166 px |
| Estilo Win32 | `0x14C80000` | `0x14C80000` | `0x14C80000` |
| Escala horizontal y vertical del SVG | 0,64 | 0,64 | — |
| Desplazamiento horizontal del SVG desde el origen CSS | 2,8 px CSS | 0 px CSS | — |
| Esquina (3, 3), centro de la cara (80, 51) y margen derecho (ancho − 2, 80), en px físicos cliente | pasa, captura, pasa | pasa, captura, pasa | — |

El preset solicita 128 × 128 px lógicos, 160 × 160 físicos a 120 DPI. La diferencia está en la geometría nativa al crear la ventana: el ancho inicial coincide exactamente con el mínimo horizontal del sistema a ese DPI; la altura y el estilo no cambian. Tao usa `CreateWindowExW` al construir la ventana y el preset de bandeja redimensiona el mismo HWND mediante `set_size`. La medición apunta al mínimo aplicado durante la creación; no se trazaron los mensajes Win32 de inicialización para confirmar en cuál se aplica.

El dibujo mantiene sus proporciones y su altura; el espacio sobrante lo centra horizontalmente unos 3,5 px físicos respecto al origen del cliente. El cálculo de [`coordinates()`](../../src/avatar/Avatar.svelte) usa ese mismo centrado para enviar la máscara de clic. Al mover el puntero sobre los tres puntos de la tabla, `WS_EX_TRANSPARENT` se activó en el margen y la esquina y se desactivó sobre la cara en ambos tamaños. No se verificó cada píxel del contorno.

## Verificación de la corrección al 125 %

Se compiló el árbol de `da8eca5` más la corrección en [`shell.rs`](../../src-tauri/src/shell.rs) incluida en el mismo commit que este registro. En Windows, el host vuelve a aplicar el tamaño lógico con la ventana oculta, antes de medirla y mostrarla. Se repitió la prueba en el mismo equipo y en el monitor a 120 DPI, con perfil nuevo, seleccionando 50 % desde la bandeja y reiniciando mediante «Salir de Boetos».

| Paso | Cliente y exterior | Superficie CSS | SVG: escala X/Y; desplazamiento X/Y | Esquina / cara / margen derecho |
|---|---:|---:|---|---|
| Arranque | 160 × 160 px | 128 × 128 | 0,64 / 0,64; 0 / 0 | pasa / captura / pasa |
| Seleccionar 50 % | 160 × 160 px | 128 × 128 | 0,64 / 0,64; 0 / 0 | pasa / captura / pasa |
| Reinicio | 160 × 160 px | 128 × 128 | 0,64 / 0,64; 0 / 0 | pasa / captura / pasa |

La bandeja mostró el 50 % marcado antes de seleccionarlo y después del reinicio. El mínimo de Windows siguió en 166 px; ya no se refleja en el ancho visible del avatar. Se verificaron la transformación del SVG en WebView2 y el estado nativo de click-through en los tres puntos, sin repetir una prueba de clic entregado a otra ventana.

Evidencia local: `%LOCALAPPDATA%\Temp\opencode\boetos-avatar-arranque-125.json`. Pasaron `cargo fmt --all --check`, `cargo test -p boetos --lib --locked` (42 pruebas) y `cargo clippy -p boetos --all-targets --locked -- -D warnings`.

## Clic en los presets 25/75/100 % y movimiento reducido (G13)

Misma corrida de bandeja a 120 DPI, con puntos de muestreo relativos × tamaño (cara: 50 % × 40 %; margen derecho: ancho − 2; esquina: 3, 3). En los tres presets —80 × 80, 240 × 240 y 320 × 320 px físicos— la cara capturó el puntero (`WS_EX_TRANSPARENT` desactivado) y la esquina y el margen lo dejaron pasar. La corrida anterior había muestreado la cara con coordenadas fijas del 50 % y a 25 % caía fuera del avatar; corregido el muestreo, el resultado es el de esta tabla. Evidencia local: `%LOCALAPPDATA%\Temp\opencode\boetos-presets-click.json`.

**G13 (movimiento reducido):** verificado a nivel app el 2026-12-18. La casilla «Movimiento reducido» del panel conmuta la preferencia que el robot consume (`data-motion` y las variantes reducidas de pose en `Robot.svelte`). En reposo (`ready`) no hay animación continua por diseño, así que no existe diferencia observable entre capturas en ese estado; forzar una pose animada para compararlas queda pendiente. El interruptor de efectos de animación de Windows se dejó en On (estado original) tras comprobarlo en Configuración.

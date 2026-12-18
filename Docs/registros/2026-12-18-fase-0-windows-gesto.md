# Fase 0 — gesto del avatar en Windows — 2026-12-18

- Ejecutó: agente OpenCode; Windows 11 Home, build 26300, AMD Ryzen 7 4800H, 31,4 GiB RAM.
- SHA: `5e6d168152a29a4ec4af8af9d753fddbb11ff63c`. Debug: `cargo build -p boetos --bin boetos --features custom-protocol --locked`. Perfil aislado con `BOETOS_DATA_DIR`.
- Escala del avatar: 96 DPI (100 %) según `GetDpiForWindow`; no se cambiaron las escalas del sistema.
- Método: una ventana WinForms de color uniforme debajo del avatar contó los `MouseDown`. Se inyectó un clic en la esquina superior izquierda, se arrastró desde el centro y se compararon los rectángulos de la ventana con `GetWindowRect`. Se inspeccionaron capturas de la composición del escritorio con `CopyFromScreen`.

| Caso | Resultado |
|---|---|
| G4 — esquina transparente | En la corrida con el fondo de prueba visible, un clic en la esquina llegó a la ventana inferior (`transparent_corner_clicks: 1`). El contador quedó en 1 tras arrastrar desde el centro: el agarre no se filtró. Las corridas en que el fondo de prueba quedó tapado no permiten evaluar este caso. |
| G6 — arrastre | El cursor se desplazó −96 px en X y −64 px en Y. La ventana reportó exactamente ese desplazamiento durante el agarre y después de soltar. Esto confirma seguimiento de posición; no mide latencia. |
| Apariencia | Las capturas compuestas muestran el escritorio a través de las zonas transparentes, sin marco visible ni recorte del dibujo en reposo ni en la pose sostenida. `GWL_STYLE` conserva `WS_CAPTION`; la observación es sobre la composición visible, no sobre los bits de estilo. |
| G8 — suelta | El panel siguió oculto y el avatar se mantuvo en la ubicación final. Las capturas fijas no verifican la secuencia completa de caída y aterrizaje. |

Evidencia fuera de Git: capturas de arrastre en `%LOCALAPPDATA%\Temp\opencode\boetos-gesture-596fa7a23291480ea8e46b7c41641c5a\` (`before.png`, `held.png`, `after.png`); corrida de clic en `%LOCALAPPDATA%\Temp\opencode\boetos-gesture-f0354fb705f2454aa236664aa7850861\`. Los recortes contienen parte del fondo del escritorio y no se publican.

Quedan pendientes otros DPI, otras zonas transparentes, foco durante el gesto, preset de tamaño, Escape, bordes y medición de fluidez. Esta prueba no cierra el conjunto de casos de fase 0.

## Repetición al 150 %

Mismo equipo y procedimiento, con perfil nuevo sobre `bdef77c10608e1692f99cdf3b2a397a010539d49`. Compilación: `cargo build -p boetos --bin boetos --features custom-protocol --locked`. El monitor principal se configuró al 150 % y el HWND del avatar reportó 144 DPI. Al terminar se restauró el 125 % original en Configuración.

| Comprobación | Resultado |
|---|---|
| Arranque con el tamaño predeterminado | Área cliente de 192 × 192 px (128 × 128 lógicos, 50 % de la base). |
| Clic por la esquina superior izquierda | Un `MouseDown` recibido en la ventana inferior. |
| Arrastre desde el centro | Cursor y ventana se desplazaron −96 px en X y −64 px en Y. Después de soltar, la ventana conservó esa posición, el contador inferior permaneció en 1 y el panel no se abrió. |
| Composición visual | Revisadas tres capturas sobre fondo uniforme: reposo, agarre y posición final. Se ven completas las antenas, los brazos y los pies, sin marco visible ni recorte en las poses capturadas. |

Evidencia fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-gesture-150-bdef77c.json` y las siguientes capturas en `Docs/assets/evidencia/fase-0/`:

| Captura | SHA-256 |
|---|---|
| `2026-12-18-windows-gesto-150-before-bdef77c.png` | `7d3afa43732c25ff9e520fafd683ab83802f47f69214dfb6203302ccd59441b8` |
| `2026-12-18-windows-gesto-150-held-bdef77c.png` | `17b148c90dc3b44f6c2efde77d9cab9e145cd6d1d9c9bbd2161423f3db2674e7` |
| `2026-12-18-windows-gesto-150-after-bdef77c.png` | `ed8a259fb78283c1571bd0d74868f244da7eea959c5ec3bf36d367ca7b438058` |

Esta repetición no midió latencia ni verificó la animación completa entre capturas, el foco durante el gesto o el arrastre entre monitores.

## Arrastre entre monitores de distinto DPI

Prueba sobre `ea5795e107f74d918f72bf143ca0f8ba9859a114`, mismo equipo, build debug (`cargo build -p boetos --bin boetos --features custom-protocol --locked`) y perfil aislado. Monitor principal a 120 DPI (125 %) y secundario a su izquierda a 96 DPI (100 %); borde común en X = 0 px físicos. Se situó el avatar cerca del borde y se arrastró desde el centro, manteniendo un solo clic presionado por recorrido. Se muestrearon la posición del cursor, el rectángulo, el DPI y el estado de click-through del HWND en siete puntos de cada recorrido.

| Caso | Ida: 125 → 100 % | Vuelta: 100 → 125 % |
|---|---|---|
| Tamaño antes y después | 160 × 160 → 128 × 128 px | 128 × 128 → 160 × 160 px |
| Captura durante el gesto | No se perdió en ninguna de las 7 muestras; sin clics en la ventana inferior durante el arrastre | Mismo resultado |
| Posición del cursor respecto al centro al cruzar | A X = −12, la ventana seguía a 120 DPI y el cursor quedó 16 px a la izquierda y 16 px arriba del centro. A X = −60, ya a 96 DPI, volvió al centro. | A X = +12, la ventana seguía a 96 DPI y el cursor quedó 16 px a la derecha y 16 px abajo. A X = +60, ya a 120 DPI, volvió al centro. |

Las capturas al cruzar muestran el avatar completo sobre ambos escritorios, sin marco visible ni recorte. Una vez en reposo, en el monitor de partida y después de cada suelta, el clic en la esquina llegó a la ventana inferior (un `MouseDown` en cada punto de control) y el sondeo desactivó el click-through sobre la cara. El panel quedó cerrado.

**Hallazgo:** el agarre se conserva, pero el ancla se desvía 16 px por eje en el borde. [`gesture.rs`](../../src-tauri/src/gesture.rs) calcula la posición con la escala del monitor del cursor, mientras que el HWND aún puede conservar el DPI del otro monitor. La prueba no acredita alineación exacta durante el cruce; sí acredita el realineamiento cuando cambia el DPI. No se midió la duración de ese desfase.

Evidencia fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-gesture-multidpi-ea5795e.json` y `Docs/assets/evidencia/fase-0/2026-12-18-windows-multidpi-*-ea5795e.png` (reposo, cruce y llegada en ambas direcciones).

### Repetición con la corrección del ancla

Sobre `14d672910b061cdba0dba9346e1551fb8efcda40` más el cambio en `gesture.rs` incluido con este registro. Mismo equipo, monitores, escalas, build y puntos de muestreo. El cálculo del ancla pasó a usar el DPI vigente de la ventana; el monitor del cursor sigue determinando la frecuencia de seguimiento y el límite de colocación.

| Punto de control | Antes | Con la corrección |
|---|---|---|
| Ida a X = −12 px | 120 DPI, desviación de −16 px por eje | 96 DPI, 128 × 128 px, desviación de 0 px por eje |
| Vuelta a X = +12 px | 96 DPI, desviación de +16 px por eje | 120 DPI, 160 × 160 px, desviación de 0 px por eje |
| Las 14 muestras del recorrido | 2 fuera del centro | 14 centradas (0,500, 0,500) |

El avatar conservó el agarre en ambas direcciones y el panel no se abrió. La ventana inferior no recibió clics durante los arrastres; sí recibió el clic en la esquina en cada uno de los tres puntos de reposo. La cara siguió capturando el puntero y las dos capturas en el borde muestran el avatar completo. Se muestreó después de 140 ms de estabilización por punto; no se midió el desplazamiento entre cuadros.

Evidencia fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-gesture-multidpi-correccion.json` y `Docs/assets/evidencia/fase-0/2026-12-18-windows-multidpi-corregido-*-14d6729.png`. Pasaron `cargo fmt --all --check`, `cargo test -p boetos --lib --locked` (42 pruebas) y `cargo clippy -p boetos --all-targets --locked -- -D warnings`.

## Secuencia de suelta, caída y aterrizaje (TK #13)

Sobre `da2dc82`, build debug con `custom-protocol`, perfil aislado y fondo de prueba uniforme. Se agarró el avatar desde el centro, se lo desplazó y se mantuvo 700 ms (pose «colgado»); al soltar se capturaron siete cuadros cada ~110 ms y la posición final. Las capturas muestran el personaje completo en reposo, colgado, en caída (ojos cerrados) y aterrizado, sin marco visible ni recorte en ninguna pose; el panel no se abrió al soltar. Evidencia fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-tk13-0720f7837a1447a39c193e6fcb891e25\` (`reposo.png`, `colgado.png`, `caida-1.png` … `caida-7.png`, `aterrizado.png`).

## Alternativa sin ratón para mover el avatar (G11)

Sobre el mismo build, con perfil aislado: se colocó el avatar en (120, 120) y se envió el atajo predeterminado `Ctrl+Mayús+Alt+Espacio` (`MOVE_SHORTCUT`). La ventana se movió sola al centro del monitor activo (−1088, 388), sin interacción con el puntero. Evidencia fuera de Git: `%LOCALAPPDATA%\Temp\opencode\boetos-g11-150054013ac14c6cb836d63709b1e633\`.

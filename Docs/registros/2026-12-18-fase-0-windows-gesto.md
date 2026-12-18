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

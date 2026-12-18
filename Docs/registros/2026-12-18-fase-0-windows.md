# Verificación parcial de fase 0 — Windows — 2026-12-18

- Equipo: AMD Ryzen 7 4800H, 31,4 GiB RAM; Windows 11 Home, build 26300.
- Panel: tema oscuro, escala efectiva 125 % (captura de 1025 × 838 px para un área lógica de 820 × 670). No se recorrieron otros DPI ni monitores.
- Ejecutó: agente OpenCode en el equipo de desarrollo.
- Commit probado: `12ffa70c6b54e56b7d1f8bb31d64f134bf376b8a`. Perfil debug, `npm run build` y `cargo build -p boetos --bin boetos --features custom-protocol --locked`.
- Herramienta: `scripts/native-smoke.ps1`, una ejecución por variante con directorios de datos aislados.

| Panel | Avatar detectado | Arranque sin robar foco | Atajo abrió y enfocó el panel | Escritura sin clic |
|---|---|---|---|---|
| Precreado | Sí | Sí | Sí | Sí |
| Bajo demanda (`BOETOS_LAZY_PANEL=1`) | Sí | Sí | Sí | Sí |

La [captura del panel al escribir](../assets/evidencia/fase-0/2026-12-18-windows-g2-panel-12ffa70.png) muestra `hola` en el campo Diff con el foco visible. También reproduce la barra de desplazamiento junto al cierre ([TK #11](https://github.com/estebanyofre/boetos/issues/11)).

La captura de la ventana transparente con `PrintWindow` salió negra y con marco: no sirve para evaluar si el avatar se compone con transparencia y sin marco sobre el escritorio. Queda pendiente verificarlo sobre el escritorio, junto con gesto, clics a través de áreas transparentes, persistencia de tamaño, teclado, movimiento reducido y otros DPI.

Esto cubre un arranque por variante de G2. Faltan la reapertura en caliente y la verificación con otra app activa. No es una medición PERF-01: las muestras debug registran aparición de la ventana, no el instante en que el campo acepta texto.

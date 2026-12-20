# ADR-0001: Shell de escritorio — Tauri 2 frente a Slint

**Estado:** Propuesta · **Se decide en:** fase 0 · **Requisitos:** UX-01, UX-02, UX-05, PERF-01

## Contexto

Boetos necesita bandeja, atajo global, una ventana de avatar transparente, siempre visible y no activable, y un panel con texto enriquecido y animaciones. Debe permanecer abierto todo el día con bajo consumo en Windows y macOS.

## Opciones

| Opción | A favor | En contra |
|---|---|---|
| **Tauri 2 + Svelte** | Ecosistema web para UI rica, streaming de texto y animación; bandeja, atajos y ventanas resueltos; IPC con capacidades por ventana. | Cada ventana usa un WebView (WebView2 / WKWebView) con costo de memoria a medir. La transparencia en macOS requiere `macOSPrivateApi`, que impide publicar en la Mac App Store. Comportamiento de foco y click-through requiere código nativo por SO. |
| **Slint** | Renderer nativo ligero; control fino de memoria. | UI rica (markdown, streaming, transiciones) más costosa de construir; menor ecosistema. |
| **Híbrido** (avatar nativo, panel WebView) | Avatar más barato en reposo. | Dos tecnologías de UI y de animación; mayor complejidad. Solo si las mediciones lo justifican. |

## Decisión propuesta

Usar Tauri 2 + Svelte para el prototipo y validar con las mediciones de [Rendimiento](../PERFORMANCE.md). Distribuir en macOS fuera de la Mac App Store (firma y notarización Developer ID).

## Criterios para aceptar o cambiar

- Cumplir las hipótesis de CPU en reposo, latencia del atajo y fluidez tras aplicar las técnicas obligatorias.
- Lograr en ambos SO: avatar que no roba foco, click-through en zonas transparentes, arrastre y comportamiento correcto entre monitores y escritorios virtuales.
- Si la memoria del avatar es el único incumplimiento, evaluar primero el híbrido antes que migrar todo.

## Consecuencias

- Mantener una capa nativa pequeña por SO en `src-tauri`: ventana no activable en Windows; `NSPanel` en macOS, con una subclase propia sobre `objc2-app-kit` (no se usó el plugin comunitario `tauri-nspanel`); y el controlador de gesto del avatar (seguimiento global del cursor, detección de suelta y Escape, movimiento de ventana) descrito en [Arquitectura](../ARCHITECTURE.md#ipc-ventanas-y-rendimiento).
- Si el controlador de gesto no puede seguir al cursor sin retraso visible en alguna plataforma, eso cuenta como incumplimiento de UX-05 en la evaluación de esta decisión.
- La exclusión de la Mac App Store se documenta en los requisitos de publicación.

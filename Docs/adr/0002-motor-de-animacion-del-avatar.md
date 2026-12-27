# ADR-0002: Motor de animación del avatar

**Estado:** Aceptada (2026-12-27) · **Decide:** el mantenedor · **Se decide en:** fase 0 (TK #146) · **Requisitos:** UX-02, UX-03, UX-05, PERF-01

## Contexto

El avatar debe expresar estados y etapas reales con transiciones interrumpibles, histéresis y reposo sin bucle continuo ([Movimiento](../MOTION.md)). Debe verse bien a distintas escalas, pausarse por completo al ocultarse y, más adelante, admitir paquetes de personajes de terceros sin código ejecutable.

## Opciones

| Opción | A favor | En contra |
|---|---|---|
| **Rive** (runtime web en canvas/WebGL) | Máquinas de estado nativas: el núcleo alimenta entradas y el archivo resuelve transiciones y blending. Vectorial, archivos pequeños, se escala sin pérdida. Lip-sync futuro con entradas numéricas. | Runtime WASM a cargar en la ventana del avatar. Editor externo con planes comerciales; verificar licencias del runtime y del editor y el formato para terceros. |
| **SVG + Web Animations API** | Sin dependencias; control total; ligero. | Transiciones, blending e interrupciones se programan a mano; más costoso de pulir y para que terceros creen personajes. |
| **Lottie / dotLottie** | Ecosistema amplio de animaciones. | Las máquinas de estado son más recientes y menos maduras; interrupción y blending limitados. |
| **Spritesheets** | Simple y predecible. | Memoria y peso altos a escalas grandes; transiciones rígidas. |

## Decisión

El avatar usa **SVG, animado con CSS y Web Animations API**.

La propuesta pedía prototipar el mismo personaje con Rive y con SVG y compararlos (calidad de las transiciones, consumo, bundle y primer cuadro, licencias y formato de paquete, fidelidad al [concepto](../assets/personajes-concepto.png), cobertura del [Catálogo de animaciones](../ANIMATION_CATALOG.md) y gesto). Ese prototipo no se hizo: **Rive no se prototipó ni se midió**, y la decisión no sale de una comparación.

## Consecuencias

- La proyección (`src/shared/avatar/projection.ts`) elige la pose; `src/shared/avatar/svg-motion.ts` y el CSS la animan. No hay un adaptador independiente del motor: cambiar de motor obliga a rehacer la animación y los personajes.
- Las transiciones e interrupciones se programan a mano.
- Un personaje es un tema de datos, sin código: `theme.json` y `character.svg` ([ADR-0006](0006-temas-de-personaje.md)). El manifiesto no declara motor.
- El estilo de gel translúcido del concepto es difícil de reproducir en SVG sin filtros caros. No se evaluaron capas raster con deformación de malla.

## Evidencia al aceptar

Todo en Windows:

- **Reposo** ([registro](../registros/2026-12-23-reposo-windows.md), release, una corrida por caso): con el avatar dormido, 0,26 % de un núcleo en total y 0,00 % en su ventana; visible y durmiéndose al empezar la muestra, 1,95 % y 160 MB.
- **Bundle** del avatar: 127,0 KiB sobre `1b722dc`, con `check-bundle-size.mjs`. La [referencia anterior](../registros/2026-12-18-fase-0-referencias.md), con un solo personaje, era de 72,3 KiB.
- **Gesto** ([registro](../registros/2026-12-18-fase-0-windows-gesto.md), build de depuración, con el robot de entonces): arrastre, colgado, caída y aterrizaje, al 125 y 150 % y entre dos monitores.
- **Tamaños y clic** ([registro](../registros/2026-12-18-fase-0-windows-tamanos.md)).
- **Cinco personajes integrados:** `every_builtin_character_meets_the_drawing_contract` y `every_builtin_palette_is_legible` (`src-tauri/src/themes.rs`) comprueban el contrato de dibujo y la legibilidad de las paletas. No hay registro visual.

## Sin medir

Quedan como seguimiento de la fase 0:

- CPU y memoria con el avatar animando.
- Avatar despierto con el protocolo completo de [Rendimiento](../PERFORMANCE.md).
- Tiempo hasta el primer cuadro.
- Fidelidad frente al concepto y registro visual de los cinco personajes.
- macOS: no hay equipo.

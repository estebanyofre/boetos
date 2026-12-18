# ADR-0002: Motor de animación del avatar

**Estado:** Propuesta · **Se decide en:** fase 0 · **Requisitos:** UX-02, UX-03, UX-05, PERF-01

## Contexto

El avatar debe expresar estados y etapas reales con transiciones interrumpibles, histéresis y reposo sin bucle continuo ([Movimiento](../MOTION.md)). Debe verse bien a distintas escalas, pausarse por completo al ocultarse y, más adelante, admitir paquetes de personajes de terceros sin código ejecutable.

## Opciones

| Opción | A favor | En contra |
|---|---|---|
| **Rive** (runtime web en canvas/WebGL) | Máquinas de estado nativas: el núcleo alimenta entradas y el archivo resuelve transiciones y blending. Vectorial, archivos pequeños, se escala sin pérdida. Lip-sync futuro con entradas numéricas. | Runtime WASM a cargar en la ventana del avatar. Editor externo con planes comerciales; verificar licencias del runtime y del editor y el formato para terceros. |
| **SVG + Web Animations API** | Sin dependencias; control total; ligero. | Transiciones, blending e interrupciones se programan a mano; más costoso de pulir y para que terceros creen personajes. |
| **Lottie / dotLottie** | Ecosistema amplio de animaciones. | Las máquinas de estado son más recientes y menos maduras; interrupción y blending limitados. |
| **Spritesheets** | Simple y predecible. | Memoria y peso altos a escalas grandes; transiciones rígidas. |

## Decisión propuesta

Prototipar el mismo personaje con Rive y con SVG + Web Animations API y elegir según:

1. Calidad percibida de transiciones e interrupciones en la revisión estética.
2. Memoria y CPU de la ventana del avatar en reposo y animando.
3. Tamaño del bundle del avatar y tiempo hasta el primer frame.
4. Viabilidad de licencias y de un formato de paquete de personaje sin código ejecutable.
5. Fidelidad al estilo visual elegido ([concepto](../assets/personajes-concepto.png)): gel translúcido con reflejos, brillo y burbujas. Este estilo es difícil de reproducir en SVG puro sin filtros caros. Por eso hay que evaluar también capas raster con deformación de malla o huesos (Rive admite imágenes con malla) y la animación por partes con brillo horneado.
6. Capacidad de cubrir el [Catálogo de animaciones](../ANIMATION_CATALOG.md): props como capas reutilizables teñidas por personaje, bucles reactivos (ritmo de fragmentos, amplitud de voz), respaldos y prioridades.
7. Soporte del gesto de agarre: pose «colgado» con balanceo desde el punto de agarre y caída con rebote, interrumpibles y combinables con el estado de la tarea.

El prototipo debe usar el personaje propuesto para el MVP (un robot con cara de pantalla) redibujado por capas, no el concepto de baja resolución.

## Consecuencias

- El contrato entre UI y motor queda abstraído en un adaptador (`AvatarRenderer`: `setInputs`, `setVisible`, `setReducedMotion`) para poder cambiar de motor.
- El manifiesto de personajes declarará motor, entradas soportadas y licencias de recursos.

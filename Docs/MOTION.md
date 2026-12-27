# Movimiento y animación

Objetivo: que Boetos se sienta vivo y pulido sin distraer ni consumir recursos en reposo. Cada animación proyecta un hecho real del núcleo. Cubre UX-02, UX-03 y UX-04 de [Requisitos](REQUIREMENTS.md); la dirección visual general está en [Experiencia visual y voz](VOICE_AND_AVATAR.md) y el motor del avatar en [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md).

## Principios

1. **Verdad antes que espectáculo:** ninguna animación sugiere progreso o éxito que no ocurrió.
2. **Continuidad:** todo cambio se interpola; nada salta de un estado a otro sin transición, salvo con movimiento reducido.
3. **Interrumpible:** una animación en curso cede ante un evento nuevo desde su pose actual, sin esperar a terminar.
4. **Calma en reposo:** sin bucles continuos cuando no hay nada que comunicar.
5. **Barato:** solo propiedades que compone la GPU; pausa total cuando no se ve.

## Tokens de movimiento

Definidos una vez en `src/shared/motion.ts` y usados por avatar y panel. Valores iniciales, a ajustar en la revisión estética de la fase 0.

| Token | Valor | Uso |
|---|---|---|
| `duration.instant` | 80 ms | Respuesta a hover y pulsación |
| `duration.fast` | 150 ms | Cambios pequeños, badges, tooltips |
| `duration.base` | 240 ms | Abrir secciones, cambiar de vista |
| `duration.slow` | 400 ms | Entradas del avatar, celebraciones |
| `ease.out` | `cubic-bezier(0.2, 0, 0, 1)` | Elementos que entran |
| `ease.in` | `cubic-bezier(0.3, 0, 1, 1)` | Elementos que salen |
| `ease.inOut` | `cubic-bezier(0.4, 0, 0.2, 1)` | Desplazamientos |
| `spring.snappy` | rigidez 0.2, amortiguación 0.8 (Svelte `spring`) | Panel, botones |
| `spring.gentle` | rigidez 0.08, amortiguación 0.6 | Balanceo al colgar y rebote al aterrizar |

Con movimiento reducido (preferencia del SO o de la app), las duraciones pasan a 0 o a fundidos ≤ `duration.fast` y los springs se sustituyen por cambios directos.

## Gramática del avatar

Cada estado visual tiene tres segmentos: **entrada → bucle → salida**. La proyección del avatar (`src/shared/avatar/projection.ts`) recibe entradas (`state`, `stage`, `attention`, `visible`, `reducedMotion`) y resuelve las transiciones; la UI no secuencia animaciones a mano.

La lista completa de animaciones, con descripción, props, respaldos y prioridades, está en el [Catálogo de animaciones](ANIMATION_CATALOG.md). Resumen de la correspondencia en el MVP:

| Estado / etapa del núcleo | Animación | Bucle |
|---|---|---|
| Sin tarea activa | `ready` (saludo una vez) | Ninguno; micro-animaciones ocasionales |
| Sin interacción durante un tiempo configurable | `standby` | Tres ciclos de Zzz y luego estático |
| `queued`, `sending`, `planning` | `thinking` | Ligero |
| `preparing_input`, `verifying`, `repairing`, `consolidating` | `analyzing` | Ligero; texto de la etapa en el panel |
| `streaming` | `executing` | Ligero, sincronizado con la llegada de fragmentos |
| `delegating` | `delegating`; hasta que el personaje la incluya, su respaldo `executing` | Ligero; una subtarea por vez (ver [Adaptador interno de revisión](AGENT_PROTOCOL.md#adaptador-interno-de-revisión)) |
| `cancelling` | `stopping` | Ligero; indica detención pendiente |
| `completed` | `success` | Una vez; luego `ready` sin saludo |
| `completed` con advertencias | `success_soft` | Una vez; badge visible |
| `failed` / `interrupted` | `error` / `warning` | Pose mantenida hasta que el usuario lo vea |
| Gesto de tomar y soltar | `tap`, `dragged`, `grabbed`, `held`, `falling`, `landing` | Según [Interacción directa](#interacción-directa) y el [catálogo](ANIMATION_CATALOG.md#animaciones-de-interacción-tomar-y-soltar) |
| Ampliación | `searching`, `listening`, `speaking`, `waiting`, `delegating`, `approval` | Según el catálogo |

### Histéresis contra parpadeos

| Regla | Valor inicial |
|---|---|
| Retraso antes de mostrar cualquier animación de trabajo (`thinking`, `analyzing`, `executing`…) | 300 ms; si la tarea termina antes, pasar directo al estado final |
| Permanencia mínima de cualquier estado de trabajo | 600 ms |
| Duración de `success` antes de volver a `ready` | 1,5 s |
| `error`/`warning` | Se mantiene hasta abrir el panel o 10 s; después queda un badge en avatar y bandeja |
| Cambios de etapa dentro de 150 ms | Se agrupan; solo se anima el último |

El panel muestra siempre el estado real inmediatamente en texto; la histéresis solo afecta a la expresión del avatar.

### Reposo

- Frame estático y micro-animaciones (parpadeo, mirada) disparadas por temporizador cada 4–9 s aleatorios, no por un bucle `requestAnimationFrame` continuo.
- Ventana oculta o minimizada: el host envía `visible=false` y el motor se detiene por completo.
- Modo estático: una pose por estado, sin bucles.

### Interacción directa

- **Clic breve:** si se pulsa y suelta sobre el personaje antes de 500 ms sin iniciar un arrastre, abrir o enfocar el chat. No abrirlo al presionar: hay que esperar para distinguir el gesto.
- **Levantar:** al mantener presionado durante 500 ms, reproducir la transición a la pose «colgado». El personaje queda suspendido del punto por donde se lo agarró y desde ahí sigue al cursor con un balanceo leve. Mantener el seguimiento aunque el puntero salga de la silueta.
- **Arrastre directo:** si se mueve el puntero más allá de un umbral de 6 píxeles lógicos antes de los 500 ms, iniciar el desplazamiento inmediatamente y descartar el clic. Si la pulsación alcanza los 500 ms, pasar a la pose «colgado» sin interrumpir el desplazamiento.
- **Soltar:** al liberar el botón después de levantar o arrastrar, reproducir una animación de caída y aterrizaje breve (la sensación de que el usuario lo tiró), sin abrir el chat. La posición final queda donde el usuario lo dejó, ajustada solo para que el personaje siga accesible. Guardar la posición por monitor al terminar; permitir dejarlo en cualquier punto de la pantalla, sin imán obligatorio a bordes ni desplazamiento por inercia.
- **Foco y cancelación:** mover al personaje sin activar su ventana. Si se cancela el gesto o se pierde la captura, limpiar temporizador y pose sin abrir el chat. En movimiento reducido, usar una pose estática al levantar y un cambio directo al soltar. El atajo global y la bandeja siguen abriendo el chat.
- **Hover:** reacción mínima (mirar al cursor) (animación `look`) solo si el avatar está en `ready` y no hay un gesto activo.
- **Clic derecho:** menú contextual con ocultar, mover a una esquina, restablecer posición y ajustes. No inicia gesto.
- **Sin ratón:** la bandeja y un atajo configurable permiten mover al personaje a esquinas o al centro del monitor activo.

#### Reglas complementarias del gesto

| Regla | Comportamiento |
|---|---|
| Captura | Al iniciar la pulsación sobre la silueta se desactiva el click-through hasta terminar o cancelar el gesto; así el cursor puede pasar por zonas transparentes sin perder el agarre. |
| Margen de la ventana | La ventana reserva un margen transparente alrededor del personaje para el balanceo y la caída sin recortes. Ese margen deja pasar los clics fuera del gesto. |
| Zona de impacto | Se calcula sobre la silueta del personaje, no sobre el brillo ni las partículas. |
| Posición accesible | Al soltar, ajustar solo si hace falta para que el personaje quede dentro del área útil del monitor (sin barra de tareas ni Dock) y con al menos el 60 % visible. |
| Cambio de monitor | Si el arrastre cruza a un monitor con otra escala, el lienzo se redimensiona sin interrumpir el gesto ni desplazar el punto de agarre. |
| Eventos durante el gesto | El avatar guarda el último estado y etapa recibidos y los aplica al aterrizar; las reglas de histéresis cuentan desde ese momento. El panel y la bandeja se actualizan de inmediato. |
| Cancelación | Pérdida de captura, tecla Escape u ocultar la ventana terminan el gesto sin abrir el chat y conservan la última posición válida. |

El gesto lo controla el **controlador de gesto** del host ([Arquitectura](ARCHITECTURE.md#ipc-ventanas-y-rendimiento)), no el arrastre nativo: `startDragging()` cede el movimiento al SO y el WebView deja de recibir de forma fiable la suelta del botón, necesaria para los 500 ms y la caída. El avatar solo informa el inicio del gesto y el punto de agarre. Reacciona a los eventos del controlador con las animaciones de interacción del [catálogo](ANIMATION_CATALOG.md#animaciones-de-interacción-tomar-y-soltar):

| Evento | Animación |
|---|---|
| `gesture_click` | `tap` |
| `gesture_drag_started` | `dragged` |
| `gesture_hang_started` | `grabbed` → `held` |
| `gesture_released` | `falling` → `landing` |
| `gesture_cancelled` | `landing` |

Durante el agarre, las muestras de velocidad del cursor alimentan el balanceo de `held` y la detección de `dizzy`. Mantener esta interacción en presentación: las animaciones de agarre tienen prioridad temporal y, al aterrizar, se retoma la expresión del estado actual de la tarea.

## Panel

- Abrir/cerrar: escala 0,96 → 1 y opacidad con `duration.base` y `ease.out`, con origen en el avatar o en la bandeja.
- Cambios de vista (conversación ↔ actividad ↔ ajustes): View Transitions API cuando el WebView la admita; si no, fundido cruzado.
- Lista de actividad: entradas con desplazamiento corto y fundido; reordenamientos con animación FLIP.
- **Streaming de texto:** acumular fragmentos y aplicarlos una vez por frame; parseo de markdown incremental (solo el bloque abierto se re-renderiza); cursor de escritura suave; reservar altura para evitar saltos. Al confirmar el resultado, las referencias aparecen como chips con un fundido escalonado corto.
- Historial largo virtualizado.

## Presupuesto técnico

- Animar solo `transform` y `opacity` en DOM; en el avatar, lienzo de tamaño fijo según escala del monitor.
- Sin trabajo por frame cuando nada se mueve.
- Objetivo de fluidez y forma de medirlo en [Rendimiento](PERFORMANCE.md).

## Accesibilidad

- El panel anuncia cambios de estado y etapa mediante una región `aria-live="polite"`; errores con `assertive`.
- Ningún estado se comunica solo por color o movimiento: texto e icono siempre.
- Sin destellos de más de 3 por segundo.

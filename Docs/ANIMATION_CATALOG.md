# Catálogo de animaciones del avatar

Lista oficial de animaciones que todo personaje debe o puede implementar. Cada animación tiene un **ID estable** en inglés (no cambia con el idioma visible), un nombre visible localizable y un **disparador real** del núcleo o del gesto. Ninguna animación se muestra si su disparador no ocurrió. Las reglas generales (entrada → bucle → salida, histéresis, tokens, reposo) están en [Movimiento](MOTION.md); la dirección visual, en [Experiencia visual y voz](VOICE_AND_AVATAR.md).

## Catálogo

### Animaciones principales

| ID | Nombre visible | Descripción | Disparador | Entrega |
|---|---|---|---|---|
| `ready` | Listo (disponible) | Saluda de manera amigable, listo para ayudar. El saludo se reproduce **una vez** y luego queda en pose de reposo con micro-animaciones (parpadeo, mirada). | Sin tarea activa. El saludo se reproduce al aparecer (inicio, mostrar desde la bandeja), al despertar de `standby` y al abrir el chat; como máximo una vez cada 10 min. | MVP |
| `thinking` | Pensando | Mano en el mentón, bombilla y engranajes girando: procesando ideas. | `queued`; `sending` hasta el primer fragmento; `planning` (ampliación). | MVP |
| `searching` | Buscando | Lupa holográfica y radar barriendo: encontrando información. | Solo cuando el ejecutor informa una herramienta de búsqueda o lectura en curso (`waiting_for_tool` de tipo búsqueda, subagente investigador). No se usa en el MVP: el resumen de diffs no busca. | Ampliación |
| `listening` | Escuchando | Auriculares puestos y ondas de audio: atento a la voz o instrucciones. | Captura de micrófono activa (push-to-talk). Siempre acompañada del indicador de micrófono en bandeja y panel. | Ampliación (VOICE-01) |
| `analyzing` | Analizando | Interactúa con gráficos, datos y un visor tecnológico. | `preparing_input` (lee y filtra el diff), `verifying` y `repairing` (valida la respuesta); `consolidating` (ampliación). | MVP |
| `executing` | Ejecutando | Escribe en un teclado holográfico con dinamismo y eficiencia. | `streaming`: el ritmo del tecleo sigue la llegada real de fragmentos y se calma si el stream se detiene. | MVP |
| `speaking` | Hablando | Se expresa con amabilidad y ondas de voz; boca o pantalla sincronizada con la amplitud. | Reproducción TTS activa. Se interrumpe en cuanto empieza una nueva captura. | Ampliación (VOICE-01) |
| `success` | Éxito / completado | Celebra con pulgares arriba y estrellas. | `completed` con validación sin advertencias. Una sola vez, luego `ready` sin saludo. | MVP |
| `standby` | En espera | Modo reposo o descanso (Zzz) con mínimo consumo visual: unas pocas «Z» y luego pose estática con ojos cerrados. | Sin tarea activa ni interacción durante el tiempo configurado (5 min por defecto) o modo silencioso. | MVP |

### Animaciones complementarias

Necesarias para cubrir todos los estados del núcleo.

| ID | Nombre visible | Descripción | Disparador | Entrega |
|---|---|---|---|---|
| `success_soft` | Completado con avisos | Pulgar arriba sin estrellas y pequeño signo de aviso; badge en el avatar. | `completed` con advertencias de validación u omisiones relevantes. | MVP |
| `stopping` | Deteniendo | Baja las manos del teclado, gesto de «alto» y un reloj pequeño: la detención está pendiente. | `cancelling`. Pasa a `ready` cuando llega `cancelled`. | MVP |
| `error` | Error | Pantalla con símbolo de error y gesto apenado, sin dramatismo. | `failed`. Se mantiene según [Movimiento](MOTION.md#histéresis-contra-parpadeos). | MVP |
| `warning` | Interrumpido | Mira alrededor, confundido, con un signo de interrogación. | `interrupted` (pérdida de sesión o cierre inesperado). | MVP |
| `waiting` | Esperando | Golpecitos con el pie y reloj de arena. | `waiting_for_tool` que no es búsqueda, o espera a otro agente. | Ampliación |
| `delegating` | Delegando | Reparte pequeños paquetes holográficos a minis de sí mismo. | `delegating` (revisión dividida y delegación desde un chat). La delegación usa además `planning`, `waiting_for_tool` (pose `tooling`) y `consolidating`. | Ampliación (AGENT-02) |
| `approval` | Necesita aprobación | Levanta la mano con un escudo o candado y mira hacia el panel. | `waiting_for_approval`. Prioridad alta; acompañado de notificación. Hoy: pausas `human.*` de workflows (TK #68), como pose sin bucle; el escudo solo en el robot integrado. | Parcial |

### Animaciones de interacción: tomar y soltar

Responden al gesto del usuario, no a la tarea, y tienen la prioridad más alta. Las reglas del gesto (500 ms, umbral de 6 px, cancelación, posición accesible) están en [Movimiento](MOTION.md#interacción-directa). Secuencia típica:

```mermaid
stateDiagram-v2
  [*] --> tap: Clic breve
  tap --> [*]: Abre el chat
  [*] --> dragged: Arrastre antes de 500 ms
  [*] --> grabbed: Pulsación de 500 ms
  dragged --> grabbed: Llega a 500 ms
  grabbed --> held
  held --> dizzy: Sacudida fuerte
  dizzy --> held
  held --> falling: Suelta
  dragged --> falling: Suelta
  falling --> landing
  landing --> [*]: Retoma la animación del estado actual
```

| ID | Nombre visible | Descripción | Disparador | Entrega |
|---|---|---|---|---|
| `look` | Mirar | Los ojos o la pantalla siguen al cursor. | Hover en `ready`, sin gesto activo. | MVP |
| `tap` | Toque | Reacción breve al clic: pequeño salto y cara de «¿sí?», sin retrasar la apertura del chat. | `gesture_click`. | MVP |
| `dragged` | Arrastrado | Se inclina en sentido contrario al movimiento, con los pies rozando, sorprendido. | `gesture_drag_started` antes de los 500 ms. | MVP |
| `grabbed` | Agarrado | Sobresalto: los pies se despegan, brazos arriba; transición hacia colgado desde el punto de agarre. | `gesture_hang_started` (pulsación de 500 ms, o 500 ms durante un arrastre). | MVP |
| `held` | Colgado | Cuelga del punto de agarre y se balancea como un péndulo según la velocidad del cursor; patalea suave y mira al usuario. | Mientras dura el agarre. | MVP |
| `dizzy` | Mareado | Ojos en espiral en la pantalla y pequeñas estrellas alrededor de la cabeza; se recupera solo. | Sacudida fuerte durante el agarre: velocidad alta con cambios de dirección repetidos en menos de 1 s. | Ampliación |
| `falling` | Cayendo | Cae una distancia corta dentro del margen de la ventana, brazos arriba, cara de «¡uy!». | `gesture_released` tras agarrar o arrastrar. | MVP |
| `landing` | Aterrizando | Toca el suelo con aplastamiento y rebote, levanta polvo o burbujas y se sacude; luego retoma la animación del estado actual. | Fin de `falling`, o `gesture_cancelled`. | MVP |

## Ficha por animación

Cada animación del paquete de un personaje se especifica con esta ficha:

| Campo | Contenido |
|---|---|
| Segmentos | Entrada, bucle y salida, o solo «una vez». |
| Duración | Entrada y salida en `duration.base` a `duration.slow`; bucle de 1,5–4 s. |
| Cara | Expresión de la pantalla o rostro (por ejemplo `^ ^` feliz, `- -` dormido, `> <` concentrado). |
| Props y efectos | Capas de utilería: bombilla, engranajes, lupa, radar, auriculares, ondas, visor, teclado holográfico, estrellas, Zzz. |
| Movimiento reducido | Pose estática representativa con su prop, sin bucle. |
| Respaldo | Animación que la reemplaza si el paquete no la incluye. |

### Valores iniciales

| ID | Segmentos | Bucle | Cara | Props y efectos | Movimiento reducido | Respaldo |
|---|---|---|---|---|---|---|
| `ready` | Saludo una vez → reposo | Ninguno (micro-animaciones por temporizador) | Sonriente | — | Pose de reposo sonriente | — (obligatoria) |
| `thinking` | Entrada / bucle / salida | 2,5 s | Concentrado, mirada arriba | Bombilla, engranajes | Mano en mentón + bombilla | `ready` |
| `searching` | Entrada / bucle / salida | 2 s | Atento | Lupa holográfica, radar | Pose con lupa | `thinking` |
| `listening` | Entrada / bucle / salida | 1,5 s, reactivo al volumen | Atento, abierto | Auriculares, ondas de audio | Pose con auriculares | `ready` + indicador de micrófono |
| `analyzing` | Entrada / bucle / salida | 3 s | Concentrado | Visor, gráficos, datos | Pose frente al visor | `thinking` |
| `executing` | Entrada / bucle / salida | Reactivo a fragmentos | Decidido | Teclado holográfico | Pose tecleando | `thinking` |
| `speaking` | Entrada / bucle / salida | Reactivo a amplitud | Hablando | Ondas de voz | Pose hablando | `ready` |
| `success` | Una vez (≈ 1,5 s) | — | Feliz `^ ^` | Pulgares arriba, estrellas | Pose de pulgar arriba | — (obligatoria) |
| `standby` | Entrada / 3 bucles / pose final | 3 s × 3, luego estático | Dormido `- -` | Zzz | Pose dormido | `ready` |
| `success_soft` | Una vez | — | Sonrisa leve | Signo de aviso | Pose con aviso | `success` |
| `stopping` | Entrada / bucle / salida | 2 s | Neutro | Mano de alto, reloj | Pose de alto | `thinking` |
| `error` | Entrada / pose mantenida | — | Apenado | Símbolo de error | Pose apenada | — (obligatoria) |
| `warning` | Entrada / pose mantenida | — | Confundido | Signo de interrogación | Pose confundida | `error` |
| `waiting` | Entrada / bucle / salida | 2 s | Paciente | Reloj de arena | Pose con reloj | `thinking` |
| `delegating` | Entrada / bucle / salida | 3 s | Organizado | Paquetes holográficos | Pose repartiendo | `executing` |
| `approval` | Entrada / bucle / salida | 1,5 s | Atento, mirando al panel | Escudo o candado | Pose con mano levantada | `ready` + notificación |

#### Interacción

| ID | Segmentos | Bucle | Cara | Props y efectos | Movimiento reducido | Respaldo |
|---|---|---|---|---|---|---|
| `look` | Continuo mientras hay hover | — | Según estado | — | Desactivada | — |
| `tap` | Una vez (≈ 250 ms) | — | Curioso | — | Desactivada | `ready` |
| `dragged` | Entrada / bucle | Inclinación según velocidad | Sorprendido | — | Pose estática inclinada | `held` |
| `grabbed` | Una vez (≈ 200 ms) | — | Sobresaltado `O O` | — | Cambio directo a `held` | `held` |
| `held` | Bucle | Péndulo físico (`spring.gentle`) alimentado por la velocidad del cursor | Sorprendido, mirando al usuario | — | Pose colgada estática | — (obligatoria) |
| `dizzy` | Una vez (≈ 1,2 s) → vuelve a `held` | — | Espirales `@ @` | Estrellitas | Desactivada | `held` |
| `falling` | Una vez (≈ 250 ms) | — | «¡Uy!» | — | Cambio directo a la pose del estado | `landing` |
| `landing` | Una vez (≈ 500 ms) | — | Aliviado | Polvo o burbujas | Cambio directo a la pose del estado | — (obligatoria) |

Animaciones **obligatorias** para cualquier paquete de personaje: `ready`, `success`, `error`, `held`, `landing`. Las demás pueden faltar y usan su respaldo.

Para el balanceo de `held` y la inclinación de `dragged`, el controlador de gesto envía la velocidad del cursor al avatar. Solo lo hace durante el gesto, por `Channel` y con un máximo de 60 muestras por segundo ([Arquitectura](ARCHITECTURE.md#ipc-ventanas-y-rendimiento)).

## Prioridad

Si hay varios disparadores activos, se muestra el de mayor prioridad:

1. Interacción (`grabbed`, `held`, `dizzy`, `dragged`, `falling`, `landing`, `tap`)
2. `listening`
3. `approval`
4. `error`, `warning`
5. `speaking`
6. `success`, `success_soft`
7. `stopping`
8. Trabajo: `delegating`, `searching`, `executing`, `analyzing`, `waiting`, `thinking`
9. `ready` (con `look`)
10. `standby`

Al terminar una animación de mayor prioridad, se aplica el último estado recibido, con la histéresis contando desde ese momento.

## Producción y rendimiento

- **Kit común de props y efectos:** bombilla, engranajes, lupa, radar, auriculares, ondas, visor, teclado, estrellas, Zzz, reloj y signos se dibujan una vez como capas independientes y se tiñen con el color de acento de cada personaje. Así un personaje nuevo solo necesita cuerpo, cara y poses.
- **Robots con cara de pantalla:** las expresiones son cambios de la pantalla; las poses mueven brazos y cabeza por partes.
- **Bucles baratos:** máximo un bucle activo a la vez. `ready` y `standby` no tienen bucle continuo: `standby` hace tres ciclos de Zzz y se queda estático. Brillos horneados, sin `blur` en vivo.
- **Pausa:** con la ventana oculta no se ejecuta ninguna animación, sea cual sea el estado.
- **Verificación:** cada animación se revisa en la galería del prototipo (fase 0) en reposo, con movimiento reducido, sobre escritorio claro y oscuro y a 100 %, 150 % y 200 % de escala.

## Manifiesto del personaje

> **Estado actual:** el manifiesto vigente es `theme.json` de un [tema de personaje](#temas-de-personaje); `character.json` queda como diseño futuro para declarar segmentos y entradas por animación.

El `character.json` declara, por cada ID del catálogo, los segmentos disponibles, las entradas que usa (por ejemplo, amplitud de voz o ritmo de fragmentos) y, si falta, se aplica el respaldo de esta tabla. Un paquete que no incluye las animaciones obligatorias se rechaza al instalarlo.

## Temas de personaje

Cada personaje es un **tema**: una carpeta con `theme.json` y `character.svg` ([ADR-0006](adr/0006-temas-de-personaje.md)). Los integrados viajan en el binario (`src-tauri/themes/`) y no se borran; los de la persona viven en `<datos>\themes\<id>\` (con `BOETOS_DATA_DIR`, bajo esa ruta). Se eligen en Ajustes › Avatar, el elegido se guarda en `<datos>\theme.default` y cambiar de tema aplica en vivo.

### `theme.json`

| Campo | Contenido |
|---|---|
| `name`, `greeting` | Texto por idioma (`es`, `en`). `name` es obligatorio, con al menos un idioma. |
| `palette` | `base`, `surface`, `line`, `ink`, `muted`, `accent`, `accent_ink` (obligatorios, `#rgb` o `#rrggbb`). Opcionales: `bar`, `hover`, `active`, `raised`, `raised_hover`, `outline`, `field`; si faltan se derivan de los obligatorios. |
| `vfx.appear`, `vfx.vanish` | `kind` (`ring`: anillo y chispas; `burst`: estallido de chispas; `bubbles`: burbujas que suben; `glitch`: división RGB y barras de interferencia; `fade`: solo opacidad), `color`, `particles` (0–24) y `duration_ms` (150–2000). |
| `sound` | `pitch` (multiplicador de frecuencia, 0,5–2) y `wave` (`sine`, `triangle`, `square`, `sawtooth` o vacío para conservar la original). |
| `silhouette` | Opcional: hasta 12 elipses `{x, y, width, height}` en el espacio 200 × 200 que definen la zona clicable. Vacía usa la del robot. |

### `character.svg`

`viewBox="0 0 200 200"` y un elemento de clase `body-rig` (ancla de todas las poses). Las demás clases son opcionales y se animan si existen: `left-arm`, `right-arm`, `head`, `face`, `eyes` (parpadeo), `typing` (tecleo en `executing`), `stars` (éxito), `dust` (aterrizaje), `gear` (pensando, herramienta), `clock` (deteniendo), `waves` (escuchando) y `sleep` (reposo). Cada grupo que gira fija su `transform-origin` en el propio dibujo (`style="transform-origin: 62px 117px"`). Un elemento con `data-eyes="happy sad wide focus sleep neutral"` solo se ve con esas expresiones, y uno con `data-pose="success success_soft"` solo en esas poses.

Los temas integrados pueden traer su propio `character.svg` (el robot teal es la excepción: lo dibuja `Robot.svelte`) y se validan igual. Como todos los dibujos comparten documento, los `id` de degradado deben llevar un prefijo propio del personaje (`ab-`, `an-`…).

El host solo admite elementos de dibujo sin prefijo (`svg`, `g`, `defs`, `symbol`, `use`, formas, `text`, `tspan`, `textPath`, `title`, `desc`, `metadata`, degradados, `stop`, `pattern`, `clipPath`, `mask`, `marker`, `filter` y `fe*`) y los de otros espacios de nombres (`sodipodi:…`): `<style>` (con o sin prefijo) y las etiquetas HTML, incluso dentro de un comentario, lo rechazan. La app quita `style` y `class` de la raíz y recorta el dibujo, clics incluidos, al 15 % por fuera de su marco. También **rechaza** el archivo entero si contiene `<script>`, atributos `on*`, `<foreignObject>`, `<image>`, `data:`, `@import` o referencias (`href`, `url()`) que no apunten a un id interno `#…`. Un tema inválido se omite con un aviso en Ajustes y en el registro.

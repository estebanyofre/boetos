# Experiencia visual, avatar y voz

## Entrega visual

**Interacción directa:** un clic abre el chat. El usuario puede arrastrar al personaje y dejarlo donde quiera; al mantenerlo presionado **0,5 segundos**, el avatar se anima como si quedara colgado de la mano, y al soltarlo aterriza con una animación breve. Ver [reglas del gesto](MOTION.md#interacción-directa).

Diseñar juntos la bandeja, el avatar y el panel: una paleta con buen contraste, tipografía legible, jerarquía clara y un personaje 2D reconocible incluso en tamaño compacto. Probar la composición sobre escritorios claros y oscuros y con distintos factores de escala. El icono y el panel deben comunicar estado también por texto.

### Dirección visual de los personajes

![Concepto de personajes](assets/personajes-concepto.png)

[Arte conceptual](assets/personajes-concepto.png) con cinco personajes en estilo gel translúcido, con reflejos, brillo y burbujas. Es referencia de dirección visual, **no un asset de producción**: 1344×756 px con unos 250 px de alto por personaje, insuficiente para pantallas de alta densidad. Se generó con IA; no quedó registrada la herramienta ni sus condiciones de uso ([Avisos de terceros](../THIRD_PARTY_NOTICES.md#arte)).

| Decisión | Detalle |
|---|---|
| Personaje del MVP | Propuesta: uno de los robots con cara de pantalla (naranja o azul). Sus expresiones se resuelven cambiando la cara de la pantalla, sin deformar el cuerpo, y son las más baratas de animar. Las criaturas de burbuja (lila y rosa) quedan para paquetes posteriores por su squash & stretch. Elección final en la revisión estética de la fase 0. |
| Asset de producción | Redibujar el personaje elegido por capas separadas (cuerpo, cabeza, cara o pantalla, ojos, boca, brazos, brillo y partículas) a 2–3× la resolución de uso, para animación por partes en SVG según [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md). Eliminar los puntos sueltos del concepto. |
| Brillo y partículas | Brillo horneado en una capa propia y partículas animadas por separado; nada de filtros `blur` en vivo. No forman parte de la zona de impacto. |
| Escritorios claros | El brillo pastel translúcido puede desaparecer sobre fondos blancos: probar sobre escritorios claros, oscuros y fotográficos y añadir un contorno o sombra sutil si hace falta. |
| Gesto | La pose «colgado» y la caída se diseñan con el propio personaje; en los robots, balanceo rígido con reacción en la pantalla; en las burbujas, estiramiento y rebote. |

El lenguaje de movimiento (tokens, gramática de estados, histéresis, panel y streaming) está en [Movimiento](MOTION.md). La lista de animaciones de cada personaje (Listo, Pensando, Buscando, Escuchando, Analizando, Ejecutando, Hablando, Éxito, En espera y las complementarias) está en el [Catálogo de animaciones](ANIMATION_CATALOG.md). El motor del avatar se decidió en [ADR-0002](adr/0002-motor-de-animacion-del-avatar.md).

| Señal observable | Presentación |
|---|---|
| Sin tarea activa | `ready`: saludo y reposo con micro-animaciones ocasionales; `standby` tras inactividad |
| `queued` o `running` | Etapa textual (`Preparando`, `Enviando`, `Escribiendo`, `Verificando`) y animación ligera, sin porcentaje inventado |
| `cancelling` | Indica que la detención está pendiente |
| `completed` | Confirmación discreta y acceso al resultado; variante con advertencias si la validación descartó referencias |
| `failed` o `interrupted` | Estado diferenciado, motivo comprensible y acción de recuperación si corresponde |

El avatar solo proyecta datos del núcleo. El host le envía una señal explícita para pausar las animaciones cuando se oculta; ofrecer modo estático y movimiento reducido. La ventana del avatar no roba el foco y deja pasar los clics en sus zonas transparentes. Probar comportamiento de foco, gesto de agarre y suelta, posición libre dentro del área útil, monitores con distinta escala y escritorios virtuales. Empezar con assets empaquetados; el soporte de personajes descargables exige validar formato, tamaño, licencia y ausencia de código ejecutable.

## Voz (ampliación)

Activar el motor bajo demanda con push-to-talk. Mostrar cuándo se captura audio incluso si el avatar está oculto; ofrecer indicador en bandeja o panel. Capturar → transcribir → pasar texto al núcleo → sintetizar respuesta. Interrumpir la síntesis al iniciar una nueva captura y liberar recursos al desactivar voz. No guardar audio crudo por defecto.

Las animaciones de voz (`listening` y `speaking` del [catálogo](ANIMATION_CATALOG.md)) y la amplitud para lip-sync se añaden al contrato visual con una nueva versión.

Comparar reconocimiento y síntesis por separado en español e inglés, con equipos reales. Medir latencia, precisión, memoria y tamaño de modelos; probar cambio o pérdida de dispositivo. Informar si sale audio o solo texto antes de usar servicios remotos. Evaluar la calidad de transcripción con un conjunto de audios propio, igual que el golden set de [Calidad](QUALITY_AND_EVALS.md).

## Personajes y temas

El avatar es un **tema de personaje** intercambiable: cada uno trae su dibujo, su paleta (que recolorea toda la app), su efecto de inicio y el carácter de sus sonidos. La persona elige el predeterminado en Ajustes › Avatar y puede agregar, editar o borrar temas propios como archivos en `<datos>\themes\`, sin tocar el programa. Formato y reglas: [Catálogo de animaciones](ANIMATION_CATALOG.md#temas-de-personaje) y [ADR-0006](adr/0006-temas-de-personaje.md). Los cinco personajes de `Docs/assets/personajes-concepto.png` están integrados: el robot teal, el alien burbuja, el astronauta naranja, la criatura rosa y el robot verde.

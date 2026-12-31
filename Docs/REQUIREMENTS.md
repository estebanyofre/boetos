# Requisitos

**Usuario inicial:** persona que trabaja en el escritorio y quiere delegar una tarea corta sin mantener abierto el chat. **Flujo de referencia:** seleccionar un diff de trabajo, revisar los datos a compartir, pedir un resumen con referencias a archivos, ocultar el panel y recibir el resultado o cancelar desde la bandeja.

**Alcance:** este documento prevalece sobre el alcance de MVP de la investigación original (documento externo al repo, §19 «Primer MVP: alcance recomendado»). Voz, Ollama y un segundo proveedor pasan a ampliación para validar primero la experiencia de escritorio, la calidad de respuesta y una tarea supervisable.

La columna **Entrega** refleja el plan original, no lo implementado: ya hay código para varios requisitos marcados como ampliación. Qué existe hoy, y dónde la implementación difiere de un requisito, se consulta en [Estado de la implementación](IMPLEMENTATION_STATUS.md).

## Experiencia y rendimiento

| ID | Entrega | Requisito y aceptación |
|---|---|---|
| UX-01 | Demo visual | Avatar 2D, bandeja y panel visualmente coherentes. Mostrar, ocultar y mover el avatar sin robar foco al trabajar en otra app; las zonas transparentes del avatar dejan pasar los clics. Abrir el panel con atajo y poder escribir. |
| UX-02 | Demo visual | Avatar y panel reflejan la misma tarea simulada. Ocultar el avatar detiene su animación mediante una señal explícita del host. Verificar escala, contraste, teclado y movimiento reducido. |
| UX-03 | Demo visual | El personaje del MVP implementa todas las animaciones marcadas como MVP en el [Catálogo de animaciones](ANIMATION_CATALOG.md), cada una con su disparador real y variante de movimiento reducido. El avatar expresa estado y etapa según [Movimiento](MOTION.md): transiciones de entrada, bucle y salida interrumpibles, sin parpadeos de estados breves y con tiempos mínimos de visualización. Las animaciones usan los tokens de movimiento compartidos con el panel. |
| UX-04 | MVP | El texto en streaming aparece de forma fluida, sin saltos de layout ni reprocesar todo el contenido con cada fragmento; el historial largo se mantiene fluido. El streaming se presenta como borrador hasta que la validación confirma el resultado. |
| UX-05 | Demo visual | Un clic breve sobre el personaje abre el chat. Se puede arrastrar y dejar en cualquier punto accesible de la pantalla. Mantener presionado 500 ms activa la pose «colgado»; al soltar después de agarrarlo o arrastrarlo, se anima la caída y no se abre el chat. Se implementan las animaciones de interacción MVP del [catálogo](ANIMATION_CATALOG.md#animaciones-de-interacción-tomar-y-soltar) (`tap`, `dragged`, `grabbed`, `held`, `falling`, `landing`), con el balanceo de `held` según la velocidad del cursor. Si la tarea cambia de estado durante el gesto, el avatar aplica el último estado al aterrizar y el panel se actualiza de inmediato. El personaje queda dentro del área útil del monitor con al menos el 60 % visible. Existe una alternativa sin ratón para moverlo (bandeja o atajo) y un menú contextual con clic derecho. Verificar movimiento reducido, monitores con distinta escala y posición conservada tras reiniciar. |
| PERF-01 | Demo visual | Medir RAM y CPU del árbol de procesos, latencia atajo→foco y fluidez de animación en Windows y macOS según [Rendimiento](PERFORMANCE.md). Registrar protocolo, equipos y resultados frente a las hipótesis iniciales; acordar presupuestos antes de la beta. |
| PERF-02 | MVP | CI controla tamaño de bundle por ventana, benchmarks del núcleo y tiempo de arranque; una regresión por encima del umbral acordado bloquea la entrega o requiere justificación registrada. |

## Tareas, datos y arquitectura

| ID | Entrega | Requisito y aceptación |
|---|---|---|
| TASK-01 | MVP | Ejecutar el resumen de un diff seleccionado con un proveedor real. El resultado contiene referencias verificables (QUAL-01) a archivos y hunks del diff, navegables desde el panel, y queda disponible al reabrir el panel. |
| TASK-02 | MVP | Cancelar desde bandeja o panel; un resultado tardío no modifica un estado terminal. Tras un cierre inesperado, mostrar el intento como interrumpido, sin repetirlo automáticamente. Los límites de tiempo de cancelación e intento están definidos y son configurables. |
| DATA-01 | MVP | Conversaciones, tareas y preferencias sobreviven al reinicio. Borrar una conversación elimina sus mensajes; pedir confirmación si la operación incluye sus tareas. |
| SEC-01 | MVP | Credenciales en el almacén del SO. Informar qué contenido se envía y a qué proveedor. El resumen inicial solo usa el contenido elegido y no modifica el repositorio. |
| ARCH-01 | MVP | Ejecutar los mismos casos de uso de tareas con SQLite o memoria y con ejecutor real o simulado, cambiando solo la composición. Verificar los contratos compartidos de persistencia, deduplicación y transiciones sin depender de Tauri. Los tipos del contrato IPC se generan desde Rust. |

## Calidad de respuesta

Detalle, métricas y procedimiento en [Calidad y evaluaciones](QUALITY_AND_EVALS.md).

| ID | Entrega | Requisito y aceptación |
|---|---|---|
| QUAL-01 | MVP | Toda referencia del resultado corresponde a un archivo y hunk presentes en el contenido enviado. La salida del modelo se valida contra un esquema y contra el diff antes de confirmarse; en el golden set no aparece ninguna referencia inventada en un resultado confirmado. |
| QUAL-02 | MVP | Existe un golden set versionado de al menos 30 diffs con expectativas verificables. Las comprobaciones deterministas corren en cada cambio con respuestas grabadas; la evaluación con proveedor real se ejecuta antes de cada release y cuando cambian prompt, modelo o parámetros, y debe alcanzar los umbrales acordados. |
| QUAL-03 | MVP | Diffs grandes: excluir archivos generados, binarios y lockfiles según reglas visibles, respetar un presupuesto de tokens y resumir por partes cuando no cabe todo. El resultado indica qué se omitió y por qué. |
| QUAL-04 | MVP | Los errores del proveedor (credenciales, límite de uso, tiempo agotado, contexto excedido, contenido rechazado, salida inválida) se clasifican y muestran con un mensaje comprensible y la acción de recuperación correspondiente. |
| QUAL-05 | MVP | Cada intento registra versión de prompt, modelo, parámetros, uso de tokens y resultado de la validación, para reproducir y comparar respuestas. |
| QUAL-06 | Ampliación | En el chat, detener o fallar conserva lo recibido como incompleto en PC y teléfono; ese texto no se lee en voz alta ni se usa como resultado de automatización. En el panel se puede reintentar la última pregunta sin duplicarla o regenerar su respuesta y volver a una versión anterior. Solo si algún intento anterior pudo producir efectos se avisa antes de repetir y se genera texto sin ejecutar acciones. Valorar resultados y exportar casos al golden set local con consentimiento explícito y revisión del contenido son ampliaciones separadas. |

## Ampliaciones

| ID | Entrega | Requisito y aceptación |
|---|---|---|
| VOICE-01 | Ampliación | Push-to-talk opcional en español e inglés; indicador de micrófono y reproducción interrumpible. |
| MODEL-01 | Ampliación | Cambiar entre modelo local y cloud sin cambiar de interfaz. Si el cambio implica enviar datos fuera, solicitar consentimiento antes del envío. Un modelo nuevo debe pasar la evaluación de QUAL-02 antes de ofrecerse como predeterminado. |
| AGENT-01 | Ampliación | Supervisar la delegación entre agentes de Boetos: subtareas, paralelismo acotado y consolidación. Los agentes externos por CLI quedan fuera (TK #93). |
| AGENT-02 | Ampliación | Un Coordinador delega en varios subagentes. Probar que reutiliza un perfil predefinido, crea uno temporal y guarda uno permanente que puede reutilizar tras reiniciar. Cada perfil tiene su propio prompt y asignaciones; la tarea principal entrega un resultado consolidado y validado. |
| CAT-01 | Ampliación | Una sección administra servidores MCP y skills y asigna elementos habilitados al Coordinador y perfiles de subagente. Comprobar que una herramienta sin asignación o revocada no se ejecuta aunque el prompt la solicite. |
| AUTH-01 | Ampliación | Conversar con la cuenta de ChatGPT de la persona mediante el inicio de sesión oficial, sin API key ([ADR-0010](adr/0010-cuenta-de-chatgpt.md)). Probar sesión vencida y límite del plan; no cambiar a facturación por API automáticamente. Claude solo se usa con API key: Anthropic no permite el login de Claude.ai en otras apps. La parte de lanzar Codex o Claude Code se retiró (TK #93). |
| EXT-01 | Ampliación | Incorporar herramientas, conectores y paquetes de personajes con permisos y revocación acordes a su alcance. |

La beta del MVP requiere UX-01 a UX-05, PERF-01, PERF-02, TASK-01, TASK-02, DATA-01, SEC-01, ARCH-01 y QUAL-01 a QUAL-05. Validar en ambas plataformas desde el prototipo; la publicación puede comenzar en Windows, con macOS como objetivo comprobado por separado.

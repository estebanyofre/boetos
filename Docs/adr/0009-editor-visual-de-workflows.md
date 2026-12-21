# ADR-0009: Editor visual de workflows

- Estado: Propuesta
- Se decide en: TK #57 (ventana y lienzo de lectura); se acepta junto con ADR-0008 al cerrar #58

## Contexto

Los workflows (ADR-0008) necesitan una pantalla «bien visual» para verlos, entender qué hicieron y, en #58, editarlos. El panel es chico para un lienzo de nodos, así que va en una **ventana propia** (`workflows`, creada por el shell como las demás). Hace falta una librería de grafos y un auto-layout que no carguen el avatar ni el panel.

Restricciones del repo: Svelte 5, colores solo con variables CSS del tema, accesibilidad por teclado, movimiento reducido, nada que cargue en el arranque de las otras ventanas.

## Opciones

1. **`@xyflow/svelte` (MIT) + `elkjs`.** Nativo en Svelte 5, nodos personalizados como componentes Svelte, minimapa, controles, zoom, selección y foco por teclado incluidos, estilos por variables CSS. ELK ofrece un layout en capas de calidad para grafos con puertos. Costo: `elkjs` pesa ~1,4 MiB sin comprimir (450 KiB gzip).
2. **`@xyflow/svelte` + `dagre`.** Más liviano (~30 KiB), pero sin soporte de puertos y con peor manejo de aristas largas; el costo de ELK se paga una sola vez y solo cuando se pide el layout.
3. **Rete.js v2.** Buen modelo de plugins, pero integración con Svelte 5 débil y más código propio para accesibilidad.
4. **Drawflow / LiteGraph.** Dibujan en canvas o con estilos propios: poca accesibilidad y no siguen las variables CSS del tema.

## Decisión

Opción 1. `@xyflow/svelte` dibuja el lienzo; `elkjs` calcula el layout cuando un nodo no trae posición guardada en `ui.positions` (que queda fuera del hash de contenido). ELK se importa **dinámicamente** (`import()`), de modo que es un chunk aparte que solo baja al abrir un workflow; si falla, rige un layout en capas determinista de respaldo (`layout.ts: layered`), que además es lo que prueban los unitarios («sin superposición»).

- El lienzo es **solo una vista**; la verdad es el modelo de ADR-0008. Las otras dos vistas (lista de pasos y JSON) leen el mismo modelo, así que un lector de pantalla o quien no use mouse tiene un camino completo.
- Lo que no se puede distinguir por color tampoco se distingue solo por color: aristas `error` y `siempre` llevan trazo y etiqueta distintos; los estados de un paso llevan texto e icono; los nodos que no pasaron en una traza van atenuados y con borde discontinuo y el texto «No pasó por acá».
- Eventos: el host avisa `workflow_changed` (invalidación sin datos, a panel y ventana). No hay secuencia que perder: la ventana se suscribe antes de la primera lectura y relee lo que muestra. Los runs en vivo se ven avanzar por esa misma vía.
- La ventana oculta (no destruye) al cerrarse y guarda tamaño y posición en `<datos>\workflows-window.json`; una geometría inservible (minimizada, fuera de todo monitor) se descarta.
- Su capability (`workflows.json`) solo da los comandos de workflows, el tema y el registro. Los comandos de workflows aceptan `panel` y `workflows`; el resto de las áreas siguen siendo solo del panel.

## Consecuencias

- El bundle de `workflows` es independiente: avatar y panel no cargan nada de esta librería (medición abajo).
- `elkjs` es la dependencia más pesada del repo. Es un chunk diferido, pero conviene revisar `@xyflow/svelte`/`elkjs` en cada actualización de Svelte.
- La ventana depende de que el catálogo del host (`workflow_manage` `catalog`) conserve los campos `ports`, `category` y `risk`.

## Validación

- `npm run test:unit` (layout sin superposición, caminos de traza, puertos), `npm run test:e2e` (lista, lienzo, pasos, JSON, trazas, sub-workflows, ejecutar, importar) y `npm run test:native:workflows` (la ventana real abre, se oculta al cerrar, se reabre y recuerda su geometría).
- Bundle (`check-bundle-size.mjs --entries avatar,panel,workflows`, KiB, incluye chunks compartidos): avatar 125,4; panel 335,4; workflows 396,6; el chunk diferido de ELK (1 452 KiB, 451 gzip) no cuenta en ninguna entrada porque se baja solo al armar un lienzo.
- Pendiente manual en Windows y macOS: 100/150/200 % de escala, temas claro, oscuro y de personaje, Narrador en la vista de pasos, un run en vivo avanzando.
## Actualización (TK #58)

El editor reutiliza el mismo lienzo con `nodesConnectable` e `isValidConnection` (las reglas viven en `src/workflows/edit.ts`, puras y con pruebas). Las posiciones y las notas van en `Workflow.ui`, fuera del hash, así que mover un nodo no invalida la aprobación. Guardar siempre crea una versión nueva en borrador; si la versión aprobada ampliaba menos permisos, el host devuelve `widens_permissions` y la ventana pide confirmación. «Ejecutar hasta aquí» es `StartRequest.until` del motor; «reejecutar desde aquí» es un dry run con `pinned` tomado de la traza.

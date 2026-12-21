# ADR-0008: Workflows como grafos acíclicos de componentes versionados

- Estado: Propuesta
- Se decide en: TK #53 (modelo y catálogo); se acepta al cerrar #58 (primer entregable usable)

## Contexto

Hoy un disparador (`agent_trigger`, schedule o hook) solo despierta a un agente con un prompt. No hay pasos con datos, condiciones ni bucles, no se pueden componer, y nada detecta que un resultado **cambió** respecto de la última medición. El caso que originó este trabajo: «revisá cada 10 minutos si tengo un correo nuevo y avisame solo cuando el contador cambie», sin gastar al agente en cada medición.

Se estudiaron n8n, Zapier, Make, Node-RED, Power Automate, Apple Shortcuts, Home Assistant, Windmill, Temporal, Dify, ComfyUI, LangGraph, Pipedream y GitHub Actions, y la búsqueda diferida de herramientas de Anthropic.

## Opciones

1. **Lista lineal de pasos** (Zapier, Shortcuts). Simple, pero no expresa ramas ni composición y obliga a esconder la lógica en prompts.
2. **Grafo con datos implícitos por item** (n8n). Cada nodo corre una vez por elemento sin que se vea. Confunde a personas y a modelos.
3. **Grafo acíclico con datos por referencia y bucles explícitos** (Windmill, GitHub Actions). Más palabras al escribirlo, pero cada dato y cada repetición se ven.
4. **Workflows como código** (Temporal). Potente, pero un modelo que genera código arbitrario es lo contrario de lo que se quiere revisar y aprobar.

Para las expresiones se consideraron JSONata, CEL, JMESPath, Rhai y `minijinja`.

## Decisión

Opción 3.

- **Modelo.** Un workflow (`boetos.workflow/v1`) es JSON con `inputs`/`outputs` (JSON Schema), `triggers`, `concurrency`, `nodes`, `edges`, `permissions` y `ui`. Cada nodo es `tipo[@versión]` de un componente del catálogo; un cambio incompatible de un componente sube su versión y no rompe lo guardado.
- **Datos y control separados.** Las aristas solo expresan orden y ramas. Los datos se leen por nombre desde las expresiones: `nodes.<id>.output`, `inputs.*`, `vars.*`, `state.*`, `trigger.*` y `loop.*`. Un nodo solo puede leer lo que corre **antes** que él en el grafo.
- **El grafo es siempre acíclico.** Los bucles (`flow.for_each`, `flow.while`) no usan aristas de vuelta: tienen un puerto de cuerpo (`each` / `body`) y el subgrafo que cuelga de él se repite por iteración; al terminar, sigue el puerto `done`. Un cuerpo no puede reunirse con lo que viene después del bucle. `flow.while` exige `max_iterations`: nunca hay un bucle sin tope.
- **Iteración explícita.** Nunca por item de forma implícita.
- **Expresiones con `minijinja`** (plantillas `{{ }}` y expresiones sueltas), con combustible acotado y variables indefinidas como error, incluso cuando una expresión *devuelve* un campo inexistente (el modo estricto no lo detecta por sí solo, y para un sondeo significaría comparar `null` con `null` para siempre). Los LLM conocen la sintaxis Jinja. CEL y JMESPath son menos expresivos; JSONata en Rust está incompleto; Rhai queda para un nodo de código posterior, con sandbox.
- **Disparadores y sondeo.** `trigger.poll` mide algo cada N y sigue solo si `detect` lo indica (`changed`, `unique`, `greatest`). La primera medición al activar solo guarda el valor; el cambio puede exigir sostenerse un tiempo (`for`); el estado se confirma solo si el run terminó bien. Los detalles de ejecución son del TK #55.
- **Ciclo de vida y versiones.** `draft → approved → active ↔ paused`. Las versiones son inmutables. Guardar contenido distinto crea la versión siguiente y vuelve a `draft` (hay que reaprobar); guardar el mismo contenido solo actualiza `ui`. El hash de contenido excluye `ui`.
- **Riesgo por componente:** `read` < `notify` < `local_write` < `external` < `destructive`. El riesgo de un workflow es el máximo de sus nodos. `notify` (aviso, voz, panel) existe aparte de `local_write` para que quien apruebe pueda distinguir «solo avisa» de «escribe en el equipo».
- **Permisos declarados** en el workflow (`fs`, `net`, `mcp`, `llm`). Un componente declara qué necesita y la validación comprueba que el workflow lo concede. Aplicarlos al ejecutar es del motor, no de los nodos.
- **Catálogo con búsqueda.** El agente no recibe los componentes en el prompt: busca con BM25 local (español e inglés, sin tildes, con coincidencia por raíz). Solo un núcleo mínimo va siempre visible (`trigger.manual`, `trigger.schedule`, `trigger.poll`, `flow.if`, `llm.call`, `notify.toast`).
- **Convivencia.** `agent_trigger` no se migra: los schedules y hooks actuales siguen como están y los workflows son un sistema aparte (decisión de la persona, 2026-12-21).
- **Crate.** Los módulos de dominio de `boetos-workflows` son puros (sin Tauri, Tokio ni SQLite). `engine/` ejecuta sobre Tokio, con puertos `RunStore` y `NodeHost`; los adaptadores de persistencia viven en `boetos-tasks` (migraciones 0014 y 0015), y los efectos de escritorio en `src-tauri`.

### Dónde se apartó del texto del TK #53

- Los componentes tienen `params_schema` y `outputs_schema`, **sin** `inputs_schema`: lo que un nodo consume en tiempo de ejecución se lee por expresión, no por puertos de datos, así que ese esquema no tendría contenido.
- Se agregó el nivel de riesgo `notify` (ver arriba).
- «Ciclos salvo dentro de `while`/`for_each`» pasó a «ningún ciclo, nunca», porque los bucles son cuerpos con puerto y no aristas de retorno.
- `json.path` usa JSON Pointer (RFC 6901) y no `jq`: es determinista y no suma una dependencia.
- Un nodo con varias aristas salientes por el mismo puerto las recorre **en orden de definición**; el paralelismo solo existe con `flow.parallel`.

### El agente como autor (TK #56)

El agente principal, solo dentro de un chat con la persona, descubre componentes por búsqueda (`find_components`; sin consulta, el núcleo de 6) y sigue el flujo buscar → describir → validar → ensayar en seco → proponer. Las acciones de workflow comparten la puerta de ajustes/MCP: fuera de un chat no llegan al anfitrión, así que ningún subagente ni automatización puede proponer ni activar workflows.

Proponer guarda un borrador con origen `agent` y le pide aprobación a la persona con un resumen generado desde la definición (disparadores, lecturas, escrituras, envíos, riesgo máximo, costo y permisos). Aprobar desde la tarjeta aprueba **y activa** la versión propuesta: con el editor todavía sin construir (#57/#58), dejarlo solo aprobado lo dejaría inerte sin pantalla para activarlo. La autonomía (ADR-0007) únicamente aprueba y activa sola riesgos `read`/`notify` que no amplíen permisos; `local_write`, `external` y `destructive` siempre piden aprobación.

No se relajó la regla de `llm.call`: como es `external`, un workflow con LLM nunca se aprueba solo. Las plantillas incluidas (sondeo + aviso, resumen diario) se buscan con `find_components {"category":"template"}` y llegan como definiciones completas para adaptar.

## Consecuencias

- Agregar un componente es una ficha en el catálogo; el validador, la búsqueda y la paleta lo reciben sin cambios.
- `llm.call` es de riesgo `external` (el contenido sale hacia el proveedor del modelo): un workflow con LLM no se aprueba solo aunque la autonomía esté activa. Se puede relajar en #56 si hace falta.
- Un workflow editado se vuelve a aprobar aunque el cambio sea menor; es deliberado.
- Los parámetros de texto con `{{` o `{%` se tratan como plantillas: un patrón de `text.regex` que los contenga necesita otra forma de escribirse.
- Dependencias directas nuevas: `minijinja`, `jsonschema` (sin las funciones de red) y `petgraph` (sin las opcionales). Con las transitivas entran 28 paquetes en `Cargo.lock`, todos MIT, MIT-0 o Apache-2.0 (verificado con `cargo metadata`).
- Actualización (TK #59, primer tramo): entran `file.*`, `http.request`, `rss.read`, `mcp.call` y `mcp.query` como puertos nuevos del `NodeHost` (`mcp_call`, `http`; los archivos los hace el motor con `permissions.fs`). `mcp.query` existe aparte de `mcp.call` porque una sonda solo puede ser de riesgo `read` y `mcp.call` es `external`. Sin dependencias nuevas: el cliente HTTP vive en `boetos-provider::fetch` (ya usaba `reqwest`) y las redirecciones se siguen a mano. Actualización (TK #62): entran el webhook local en loopback con token por workflow en el almacén del SO y la carpeta vigilada por sondeo; ambos despachan por el planificador con los topes comunes. Quedan para otro TK: `human.*`, utilidades de flujo, `mcp.read_resource` y pedir el permiso «siempre» al aprobar. Actualización (TK #66): entran `human.*` con el estado `waiting_for_human`; la espera vive en el motor y, tras un reinicio, el run se vuelve a recorrer reutilizando los pasos con efectos. Actualización (TK #67, #68, #70, #71, #72): los «otro TK» anteriores ya están hechos (permiso «siempre» al aprobar, pausas en el panel y el avatar, utilidades, portapapeles y apertura, `mcp.read_resource`).
- Pendiente para aceptarla: ejecución, disparadores y editor (#54 a #58) y la medición de CPU en reposo del planificador (#55).

## Validación

`cargo test -p boetos-workflows --locked` y `cargo test -p boetos-tasks --test workflows_sqlite --locked`. Los ejemplos del catálogo se validan contra sus propios esquemas, y la búsqueda se prueba con consultas reales (incluido el caso del correo).

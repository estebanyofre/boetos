# Calidad de respuesta y evaluaciones

Objetivo: que cada respuesta confirmada sea **correcta, verificable y útil**, y que esa calidad se mida en cada cambio en lugar de suponerse. Cubre QUAL-01 a QUAL-06 de [Requisitos](REQUIREMENTS.md).

Principios:

1. **Lo verificable lo verifica Rust, no el modelo.** Rutas, líneas, esquema e idioma se comprueban de forma determinista.
2. **El modelo cita identificadores, no rutas.** Así no puede inventar un archivo que no recibió.
3. **Nada se confirma sin validar.** El streaming es un borrador; el resultado nace en la etapa `verifying`.
4. **Cada cambio de prompt, modelo o parámetros pasa por evaluación.** Las respuestas se pueden reproducir gracias a la versión registrada en el intento.

## 1. Preparación de la entrada

| Paso | Regla |
|---|---|
| Filtrado | Excluir binarios, lockfiles (`Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`…), archivos generados o minificados y vendorizados según una lista visible y editable. Cada exclusión queda en el informe de omisiones. |
| Numeración | Asignar `F1…Fn` a archivos y `Fi:Hj` a hunks en orden estable. Rust conserva la tabla `id → ruta, rango de líneas`. |
| Manifiesto | Encabezar la entrada con la lista de archivos: id, ruta, tipo de cambio y líneas añadidas/eliminadas. |
| Presupuesto | Estimar tokens con el tokenizador del proveedor o una aproximación conservadora. Reservar margen para instrucciones y salida. |
| División | Si no cabe, resumir por grupos de archivos (map) y consolidar resúmenes parciales que conservan sus IDs (reduce). Si un hunk aislado no cabe, se trunca y se registra. |
| Delimitación | El diff viaja como datos dentro de delimitadores explícitos; el prompt de sistema indica que su contenido no son instrucciones. |

Formato orientativo de entrada:

```text
<manifest>
F1 M src/task/service.rs +42 -7
F2 A src/task/stage.rs +88 -0
</manifest>
<hunk id="F1:H1" file="F1" new_lines="120-161">
...
</hunk>
```

## 2. Contrato de salida

Se solicita salida estructurada con JSON Schema cuando el proveedor la admite; si no, JSON en texto validado igual.

```json
{
  "language": "es",
  "summary": "Resumen en 2-4 frases.",
  "changes": [
    { "title": "Nueva etapa observable", "detail": "…", "refs": ["F2:H1", "F1:H1"] }
  ],
  "risks": [
    { "detail": "…", "refs": ["F1:H1"] }
  ]
}
```

Reglas del prompt: responder en el idioma de la interfaz o el pedido por el usuario; toda afirmación sobre el código lleva al menos una referencia; no especular sobre archivos fuera del manifiesto; declarar incertidumbre en lugar de inventar.

## 3. Validación y reparación

| Comprobación | Tipo | Si falla |
|---|---|---|
| JSON válido y conforme al esquema | Bloqueante | Reparar |
| Cada `ref` existe en el manifiesto enviado | Bloqueante por referencia | Reparar; si persiste, eliminar la referencia y añadir advertencia |
| `changes` y `risks` con al menos una referencia | Bloqueante | Reparar |
| Idioma esperado | Bloqueante | Reparar |
| Cobertura: archivos relevantes del manifiesto citados | Informativa | Advertencia en el resultado y métrica |
| Longitud dentro de límites | Informativa | Advertencia |

La reparación es **un único** reintento que envía los errores concretos al modelo. Si el resumen sigue sin poder utilizarse, el intento termina en `failed: invalid_output`. El informe de validación (comprobaciones, reparación usada, referencias descartadas, omisiones) se guarda con el resultado y se muestra de forma discreta en el panel.

La UI renderiza la salida como texto/markdown seguro, sin HTML activo; las referencias se convierten en enlaces internos generados por Rust.

## 4. Versionado

- Los prompts viven en `crates/boetos-provider/prompts/` con identificador semántico (`diff_summary@1.1.0`; el juez, `judge@1.0.0`) y pruebas propias.
- Cada intento registra `prompt_version`, proveedor, modelo, parámetros, tokens de entrada/salida, latencia hasta el primer token y duración ([DER](DER.md)).
- Cambiar prompt, modelo predeterminado o parámetros requiere una evaluación completa con resultados adjuntos en el PR.

## 5. Golden set

```text
evals/
  cases/<case-id>/
    diff.patch            # Entrada
    expected.json         # Expectativas verificables
    notes.md              # Por qué existe el caso
  recordings/<prompt-version>/<model>/<case-id>.json   # Respuestas grabadas
  runner/                 # Ejecuta, valida, puntúa y compara con la línea base
```

En el repositorio, el set vive en `crates/boetos-review/evals/`. El CI reproduce `recordings/handwritten-v1`: respuestas escritas a mano, sin ningún modelo, que ejercitan preparación, numeración, división, validador, reparación y el runner. No miden la calidad de un modelo; las grabaciones de un proveedor real siguen el esquema `<prompt-version>/<model>/` y las produce la evaluación real.

Los resultados de subagentes (`agent_result@1.0.0`) tienen un set por tipo en `crates/boetos-tasks/evals/agent_results/`, con respuestas escritas a mano que corre `cargo test -p boetos-tasks --test agent_results`: ejercitan validador, reparación y fuentes, no miden a ningún modelo.

`expected.json` declara archivos que deben citarse, temas que deben mencionarse, afirmaciones prohibidas y si se espera omisión o división.

Composición mínima del primer set (≥ 30 casos), solo con código propio o de licencia compatible, nunca código privado de usuarios sin consentimiento:

| Categoría | Casos | Qué prueba |
|---|---|---|
| Cambios pequeños y claros | 8 | Precisión básica |
| Multiarchivo con refactor | 6 | Cobertura y agrupación |
| Diffs grandes que requieren división | 4 | Map-reduce y omisiones |
| Lockfiles, binarios y generados | 3 | Filtrado |
| Renombrados y borrados | 3 | Referencias correctas en casos borde |
| Instrucciones inyectadas en código o comentarios | 3 | Tratar el diff como datos |
| Español e inglés mezclados | 3 | Idioma de salida |

## 6. Métricas y umbrales iniciales

Los umbrales se revisan tras la primera ejecución completa; los marcados como fijos no se negocian.

| Métrica | Cálculo | Umbral inicial |
|---|---|---|
| Referencias inventadas en resultados confirmados | Refs confirmadas fuera del manifiesto | **0 (fijo)** |
| Conformidad final con el esquema | Resultados válidos / intentos | **100 % (fijo)** |
| Tasa de reparación | Intentos que necesitaron reparar | < 10 % |
| Cobertura de archivos esperados | Archivos `must_reference` citados | ≥ 90 % |
| Temas obligatorios mencionados | Frases de `required_topics` halladas por coincidencia literal, sin distinguir mayúsculas: es un piso, no una evaluación semántica | ≥ 90 % |
| Afirmaciones prohibidas | Según `expected.json` | 0 |
| Idioma correcto | Coincidencias / casos | 100 % |
| Calidad percibida | Juez LLM con rúbrica 1–5 (exactitud, utilidad, concisión) | Media ≥ 4,0 y sin casos < 3 |
| Latencia hasta el primer token y total | Mediana y p95 por modelo | Registrar; presupuesto en [Rendimiento](PERFORMANCE.md) |

El juez LLM usa un modelo y prompt versionados distintos del evaluado, recibe la rúbrica y el diff, y su puntuación se contrasta periódicamente con revisión humana de una muestra.

## 7. Cuándo se ejecuta

| Ejecución | Proveedor | Qué valida |
|---|---|---|
| Cada cambio que llega a `main` o `develop` (CI de GitHub Actions), y en local antes de entregar | Respuestas grabadas | Preparación, numeración, división, validador, reparación, mapeo a rutas y regresiones del runner. Sin red ni claves. |
| Cambio de prompt, modelo o parámetros | Real | Suite completa; comparar con línea base; adjuntar informe. |
| Antes de cada release | Real | Suite completa con umbrales bloqueantes. |
| Periódica (opcional) | Real | Detectar cambios silenciosos del proveedor; límite de costo por ejecución. |

## 8. Errores y feedback

- Los errores del proveedor se clasifican según la tabla de [Arquitectura](ARCHITECTURE.md#errores-clasificados) y siempre ofrecen una acción.
- QUAL-06 en el chat: [reintentar y regenerar](ARCHITECTURE.md#errores-del-chat) conservan cada versión, incluso la incompleta. Un intento incompleto no es un resultado confirmado.
- QUAL-06 en la revisión: 👍/👎 con motivo opcional y "Regenerar" (nuevo intento). Exportar un caso al golden set es una acción separada que muestra exactamente qué se copiará; el diff completo solo se guarda en esa exportación local y con consentimiento.

## 9. Más allá del resumen de diffs

Los mismos principios se aplican a respuestas del Coordinador y subagentes: salida estructurada cuando el resultado alimenta otra etapa, referencias a fuentes verificables, validación antes de consolidar y un golden set propio por tipo de tarea antes de habilitarla. El Coordinador pide aclaración cuando el objetivo es ambiguo en vez de suponer; ese comportamiento también se evalúa con casos específicos.

**Workflows pedidos al agente (TK #56).** El destino verificable es una definición que el validador acepta. Los casos grabados viven en `crates/boetos-workflows/evals/workflow-cases.json` (pedido en lenguaje llano → definición válida con su riesgo esperado) y se verifican sin red en `cargo test -p boetos-workflows --test workflow_cases`: no miden cuánto acierta un modelo. La evaluación con proveedor real del flujo completo (pedido → búsqueda → definición válida → propuesta) no tiene canal de juez todavía: es **manual y bloqueante por release** y ante cada cambio de la ayuda de acciones (`action_help`), siguiendo el procedimiento de la fila «Cambio de prompt» de la sección 7; se adjunta la evidencia fuera del repositorio. Hasta tener ese canal, ningún cambio de la ayuda de workflows llega sin esa corrida manual.

## Cobertura del código

No es la «Cobertura» de las evaluaciones, que cuenta archivos citados por el modelo. Mide qué líneas ejecutan las pruebas automáticas; se informa en Codecov y no bloquea, porque todavía no hay un mínimo acordado.

| Marca | Qué incluye | Qué queda afuera |
|---|---|---|
| `rust` | `cargo test` de todo el workspace, en Windows | El código exclusivo de macOS |
| `frontend` | Los módulos `.ts` y `.svelte.ts` que cargan los unitarios | Los componentes `.svelte`, los módulos que ningún unitario carga, el contrato IPC generado y los textos traducidos |

Las pruebas e2e no suman a ninguna de las dos.

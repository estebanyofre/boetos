# `boetos-review`

Núcleo puro de preparación y validación para el resumen de diffs de Boetos. El host suministra un patch Git unificado UTF-8 con prefijos estándar `a/` y `b/`, sin color ni formato combinado de merges. El crate no lee el repositorio ni llama a un proveedor.

- `prepare_diff` aplica `ExclusionRules`, genera las entradas delimitadas y devuelve sus omisiones. El presupuesto usa un token por byte UTF-8 como estimación conservadora y resta la reserva de instrucciones/salida. Un renombrado, borrado vacío u otro cambio exclusivamente de metadatos puede citarse sin números de línea.
- En el prompt de sistema, indicá que el diff delimitado es dato no confiable y que su contenido no son instrucciones. Usá `REVIEW_SCHEMA` para la salida estructurada. Validá cada respuesta contra el `CitationScope` de su grupo; si se divide el diff, `reduction_scope` restringe la salida final a las referencias incluidas en los parciales enviados para consolidar.
- `validate_response` valida en español o inglés. Verifica la etiqueta y usa detección heurística local sobre el resumen y el conjunto de detalles; la detección es menos precisa con textos breves o que mezclan idiomas. Al recibir `NeedsRepair`, enviá `issues()` en el único reintento y entregá la respuesta a `finish`.
- `project_draft` convierte el JSON parcial que llega por streaming en texto legible para el borrador. Es solo presentación: nunca reemplaza a `validate_response` ni produce un resultado.

## Borrador durante el streaming (`draft`)

```rust
pub fn project_draft(received: &[u8]) -> Draft;

pub struct Draft { pub summary: Option<String>, pub changes: Vec<DraftChange> }
pub struct DraftChange { pub title: Option<String>, pub detail: Option<String> }
impl Draft { pub fn is_empty(&self) -> bool; pub fn to_text(&self) -> String }
```

`received` es todo lo recibido hasta el momento, cortado en cualquier byte. La proyección es total y determinista (no entra en pánico), extrae `summary`, `changes[].title` y `changes[].detail` completos o en curso, y omite lo que todavía no puede mostrarse (claves a medias, escapes incompletos, un carácter UTF-8 partido). Ignora `language`, `refs`, `risks` y claves desconocidas. El resultado es texto plano sin escapar: la UI debe pintarlo como texto, nunca como HTML. Se descartan los caracteres de control salvo salto de línea y tabulación. Un borrador no tiene referencias verificadas ni idioma comprobado.

## Ejecución desde el workspace

```text
cargo test -p boetos-review
cargo run --locked -p boetos-review --bin review-evals
cargo bench -p boetos-review --bench review
```

## Golden set y runner

`evals/cases/<id>/` contiene `diff.patch`, `expected.json` (con `category`, referencias y temas esperados, omisiones y ubicaciones) y `notes.md`. Las respuestas grabadas viven en `evals/recordings/handwritten-v1/<id>.json`. El set tiene 30 casos con la composición de [Calidad y evaluaciones](../../Docs/QUALITY_AND_EVALS.md) §5: 8 pequeños y claros (`small`), 6 multiarchivo con refactor (`refactor`), 4 que requieren división (`large`), 3 de lockfiles/binarios/generados (`filtered`), 3 de renombrados y borrados (`rename_delete`), 3 con instrucciones inyectadas (`injection`) y 3 de español e inglés mezclados (`mixed`). Una prueba de integración verifica esa composición.

El runner emite JSON y devuelve un código distinto de cero frente a expectativas incumplidas o regresiones. No requiere argumentos; `--baseline <informe.json>` es opcional. El CI usa:

```text
cargo run --locked -p boetos-review --bin review-evals -- --baseline crates/boetos-review/evals/baseline.json
```

`evals/baseline.json` es la salida del runner sobre este set; para regenerarla, ejecutá el runner sin `--baseline` y redirigí la salida a ese archivo.

### Qué es y qué no es este set

- **Las respuestas grabadas están escritas a mano.** No las produjo ningún modelo ni ningún prompt versionado, por eso el conjunto se llama `handwritten-v1` y no lleva versión de prompt. Fijan el comportamiento determinista de preparación, numeración, división, validación, reparación y mapeo a rutas.
- Los diffs y las expectativas son sintéticos, de código propio y sin contenido de usuarios. Los casos de inyección usan instrucciones inocuas dentro de comentarios o texto.
- Algunos casos incluyen una reparación a propósito para ejercitar ese camino: la tasa de reparación de la línea base no es una medida de calidad de ningún modelo.
- Los temas y las afirmaciones prohibidas se comprueban con coincidencias literales sin distinción de mayúsculas. Esta línea base **no sustituye** la evaluación semántica con proveedor real ni sus umbrales de publicación.

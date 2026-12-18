# `boetos-provider`

Flujo Rust de revisión defensiva de diffs, con preparación y validación de `boetos-review`. No depende de Tauri ni del servicio de tareas.

## Integración con el host

```rust,no_run
use std::sync::Arc;
use boetos_provider::{CancellationToken, ModelProvider, ReviewConfig, ReviewCoordinator};
use boetos_review::Language;

# async fn example(provider: Arc<dyn ModelProvider>, patch: &str) -> Result<(), Box<dyn std::error::Error>> {
let coordinator = ReviewCoordinator::new(provider, ReviewConfig::new(Language::Spanish));
let plan = coordinator.prepare(patch)?;
// Antes de enviar: usar plan.provider_info() y plan.prepared() en la vista de privacidad.
let result = plan.run(&CancellationToken::new(), |event| {
    // El host proyecta Sending, Fragment y Verifying a sus etapas y canal.
    drop(event);
}).await?;
// Confirmar result en el servicio de tareas.
# Ok(())
# }
```

`prepare` no usa red: produce un `ReviewPlan` que mantiene el mismo proveedor, con grupos, referencias y omisiones inspeccionables. El presupuesto usa el contexto del modelo y reserva instrucciones, esquema, salida y margen para diagnóstico; si el envoltorio real excede el margen, divide de nuevo antes de enviar.

`ReviewPlan::run` envía los grupos en orden y valida cada uno en su alcance. Hace como máximo **una** reparación en todo el intento. Si hay varios grupos, el resumen consolidado se valida contra la unión de las referencias estructuradas de los grupos que recibió. Si las revisiones parciales no caben en el contexto, `consolidation_over_budget` indica que el host puede mostrar directamente los grupos validados. `ReviewRun` conserva todos los grupos, sus informes y ubicaciones, las omisiones y las métricas por llamada incluso cuando hay una consolidación. Una selección sin material revisable devuelve las omisiones sin llamar al proveedor.

Cada `ReviewEvent::Sending(CallKind)` identifica grupo o consolidación, y si es una reparación. `Fragment` conserva ese identificador para que el host mantenga borradores separados. `Verifying(CallMetrics)` permite registrar uso aun si el intento falla después. `ReviewError::code()` da el código estable; `ReviewError::Provider(ProviderError::Cancelled)` indica cancelación local. El host conserva el plazo total y la confirmación de estado y resultado.

## Adaptadores

1. Componé un `Arc<dyn ModelProvider>` con `OpenAiCompatible::new(OpenAiConfig, Option<&str>)` o `RecordedProvider::from_recordings(...)`. Para OpenAI, `OpenAiConfig::openai(model, context_window)` configura el endpoint oficial; el host elige el modelo, su contexto y obtiene la credencial. Para un endpoint compatible, configurá `endpoint` (URL completa) y `provider_id`.
   - **Modelo local:** `OpenAiConfig::ollama(model, context_window)` apunta a Ollama en `http://127.0.0.1:11434/v1/chat/completions` (`provider_id` `ollama`, sin credencial, `OutputMode::JsonText` porque esa ruta no acepta `json_schema`). El destino queda como `Loopback` y se aplican las mismas validaciones (modelo, contexto, límite de salida). Cambiar entre local y cloud es cambiar de preset: la interfaz (`ReviewCoordinator`, eventos, validación) es idéntica y los datos no salen de la máquina.
2. `info().metadata` incluye proveedor, modelo solicitado, la versión `diff_summary@1.1.0` y parámetros serializables para persistir al iniciar el intento. El proveedor usa `boetos_review::REVIEW_SCHEMA`.
3. Cada llamada de bajo nivel `ModelProvider::review` devuelve un borrador sin validar. Cancelar interrumpe la llamada local, incluso si espera cabeceras o datos; no retira los datos enviados ni confirma que el procesamiento remoto haya terminado.

El endpoint debe hablar Chat Completions por SSE con una elección, `finish_reason: "stop"` y `data: [DONE]` para completar el borrador. Si no admite `json_schema`, elegí `OutputMode::JsonText` explícitamente; si no admite el evento de uso, desactivá `include_usage`. El adaptador envía `store: false`, requiere HTTPS y una credencial en destinos remotos, y admite HTTP sin credencial para IPs literales de loopback. No sigue redirecciones, no usa proxies del entorno ni reintenta automáticamente. El tiempo total del intento y la política de privacidad del destino le corresponden al host.

`Recording` se puede deserializar de JSON (`fragments`, `usage`). Para un intento completo por grupos, usá `RecordedProvider::from_sequence(model, context_window, prompt_version, steps)` con una entrada por llamada; cada `RecordingStep` tiene un `turn` esperado y un `reply`. Creá un adaptador nuevo por ejecución de cada caso. Los constructores rechazan una versión de prompt diferente de `PROMPT_VERSION`.

## Evaluación real (`real-evals`)

Ejecuta el golden set de `boetos-review` (`evals/cases`, `expected.json`) a través de `ReviewCoordinator` y emite un informe JSON por stdout. Los casos, las expectativas y la validación son los de `boetos-review`; el puntaje es el de `boetos_review` (`ExpectedCase`, `CaseReport`, `EvalReport`), el mismo que usa `review-evals`: hay una sola implementación. `src/eval.rs` sólo agrega llamadas al proveedor, latencias, umbrales e informe. En los casos que fuerzan la división con un presupuesto propio (`context_tokens`), división, omisiones y líneas se comparan con la preparación de referencia, no con la del coordinador.

```text
# Offline, sin red ni clave (verifica el runner; NO evalúa ningún modelo)
cargo run --locked -p boetos-provider --bin real-evals -- --replay

# Real y FACTURABLE: exige consentimiento explícito y una clave en el entorno
$env:BOETOS_EVAL_API_KEY = '<clave>'
cargo run --locked --release -p boetos-provider --bin real-evals -- \
  --i-accept-billing --model <id> --context-window <tokens> [--baseline informe-anterior.json] > informe.json
```

Sin `--replay` ni `--i-accept-billing` no se ejecuta nada (código 2); la clave sólo se lee de la variable (`--key-env` cambia su nombre) y nunca se imprime. Opciones: `--endpoint`, `--provider-id`, `--max-completion-tokens`, `--json-text`, `--no-usage`, `--case ID`, `--evals-dir`, `--recording-set`.

El informe incluye las métricas de QUALITY_AND_EVALS §6 (conformidad, referencias inventadas, tasa de reparación, cobertura de archivos, temas literales, afirmaciones prohibidas, idioma, latencia al primer token y de llamada, mediana y p95, y tiempo por caso), umbrales y comparación con la línea base. Bloquean (código 1) sólo los umbrales fijos —referencias inventadas = 0 y conformidad = 100 %— y las regresiones contra la línea base. Una línea base sólo es comparable con una corrida del mismo tipo (`live` o `replay`).

Las grabaciones de `boetos-review` (antes `synthetic-v1`) están escritas a mano: un informe `replay` lo declara (`origin.answers_from = handwritten_recording`) y sus latencias y tokens no existen. Un replay nunca autoriza un release.

### Juez con rúbrica (`judge@1.0.0`)

Prompt y esquema versionados en `prompts/judge@1.0.0.txt` y `.schema.json`. Puntúa de 1 a 5 exactitud, utilidad y concisión; recibe la rúbrica en el mensaje de sistema y el diff y la respuesta evaluada como datos dentro de un único `<judge_data>` (mismo enmarcado defensivo que la revisión). Es una llamada aparte, sin reparación: si la salida no cumple el contrato, el caso queda sin puntaje (`judge_error`) y el juez `incomplete`. El mismo `OpenAiCompatible` atiende revisión y juicio; sólo cambian prompt, esquema y metadatos (`prompt_version`).

```text
cargo run --locked --release -p boetos-provider --bin real-evals -- \
  --i-accept-billing --model <evaluado> --context-window <tokens> \
  --judge-model <otro-modelo> [--judge-context-window N] [--judge-endpoint URL] [--judge-key-env VAR] [--judge-provider-id ID] \
  [--release] [--export-sample muestra.json --sample-size 5] > informe.json
```

- El juez corre sólo con `--i-accept-billing` y `--judge-model` explícito, una llamada facturable por caso confirmado (el diff y la respuesta viajan al endpoint del juez, que se imprime por stderr antes de empezar). Sin `--judge-model` no corre y el informe dice `quality_judge.status = not_integrated`.
- Si el modelo del juez es el evaluado, `quality_judge.independent = false` y el umbral `quality_judge_independent` falla.
- Informe: puntajes por caso (`cases[].judgement`), medias por dimensión, media, mínimo y `decision` (`pass`/`fail`/`incomplete`). Umbrales de §6: media ≥ 4,0 y ninguna dimensión de ningún caso por debajo de 3 (más estricto que una media por caso), con todos los casos juzgados.
- **Sin `--release`** sólo bloquean (código 1) los umbrales fijos y las regresiones de línea base; el resto son advertencias. **Con `--release`** bloquea además cada umbral no cumplido (reparación, cobertura, temas, afirmaciones prohibidas, idioma, media y mínimo del juez, independencia) y cada incumplimiento de `expected.json`. `--release` exige `--judge-model` y no admite `--replay`.
- `verdict.release_authorized` sólo es `true` con `--release`, corrida real (no replay), juez integrado e independiente, todos los umbrales cumplidos y sin regresiones; si no, `release_blockers` dice por qué.
- Contraste humano: `--export-sample FILE` escribe un archivo local nuevo (no sobrescribe) con casos juzgados espaciados de forma pareja más todo caso con un puntaje < 3: diff, respuesta, puntajes del juez y campos `human` vacíos. No envía nada más; la comparación periódica con una persona sigue siendo manual.
- Replay: `--replay` reproduce el juez con `evals/judge-replay/handwritten-v1.json` (escrito a mano, no es salida de ningún modelo; `quality_judge.status = replayed_handwritten`). Sus puntajes sólo prueban el camino del juez.
- No evaluado: ninguna llamada real al juez ni al modelo se ejecutó; el juez no tiene calibración contra humanos todavía.

### Catálogo de modelos evaluados (MODEL-01 / QUAL-02)

Un modelo sólo puede ofrecerse como predeterminado si una corrida **real** de `real-evals` con `--release` pasó todos los umbrales de §6 con un juez independiente y sin bloqueos. `src/catalog.rs` mantiene el catálogo versionado (`catalog_version = 1`) con entradas `{ provider_id, model, context_window, output_mode, prompt_version, max_completion_tokens, evaluated_at, metrics }`; `metrics` resume la corrida (conformidad, referencias inventadas, reparación, cobertura, temas, afirmaciones prohibidas, idioma, media y mínimo del juez).

```bash
# FACTURABLE: si la corrida califica, agrega/reemplaza su entrada en el catálogo local
cargo run --locked --release -p boetos-provider --bin real-evals -- \
  --i-accept-billing --model <id> --context-window <tokens> --judge-model <juez> --release \
  --emit-catalog modelos.json > informe.json
```

- `catalog_entry(&Report)` devuelve la entrada o la **lista completa de motivos** por los que no califica: replay o respuestas no reales, modo distinto de `--release`, bloqueos, umbral de §6 incumplido, juez ausente o no independiente, prompt distinto del actual (`diff_summary@1.1.0`), metadatos incompletos o informe sin fecha/ventana. El informe ahora incluye `generated_at` (época Unix) y `context_window`.
- `--emit-catalog` agrega la entrada sin tocar las demás; misma `provider_id` + `model` significa re-evaluación y la reemplaza. Si la corrida no califica, **no** escribe nada, lista los motivos por stderr y termina con código 1. En `--replay` se rechaza antes de correr (código 2).
- La carga (`load_catalog` / `read_catalog`) rechaza el archivo entero ante cualquier entrada malformada, con `prompt_version` vencido, duplicada o con límites imposibles: nada se ignora en silencio. Un modelo catalogado con un prompt viejo deja de ser elegible al actualizar el prompt y debe re-evaluarse.
- Las entradas de ejemplo que usan las pruebas provienen de informes de prueba hechos pasar por reales; no hay todavía una evaluación real registrada, así que ningún modelo está certificado.

Una configuración inválida se detecta en `OpenAiCompatible::new` (esquema, URL, credencial, límites) y en `ReviewCoordinator::prepare` (`InvalidBudget`), antes de cualquier intento. `ProviderError::InvalidConfiguration` en medio de un intento sólo puede venir de un 400/404/405 del servidor; el host debería tratarlo como `provider_unavailable`, porque `boetos-tasks::ErrorCode` no tiene equivalente. Un stream que cierra limpio tras `finish_reason: stop` sin `[DONE]` se acepta; un stream cortado antes de `stop` no.

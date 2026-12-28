//! Resultado estructurado de un subagente (`agent_result@1.0.0`, TK #148).
//!
//! Código puro: instrucciones para el modelo, validación de su respuesta y el informe que se
//! guarda con la ejecución. Las fuentes las numera el anfitrión con lo que el subagente leyó; el
//! modelo solo puede citar esos identificadores, y lo que no sea válido no llega a quien delegó.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Nombre y versión del esquema; se guarda con cada ejecución que lo usa.
pub const RESULT_SCHEMA: &str = "agent_result@1.0.0";
/// El esquema en JSON Schema, el mismo que [`validate_result`] hace cumplir.
pub const RESULT_SCHEMA_JSON: &str = include_str!("../schemas/agent_result-1.0.0.json");

const MAX_SUMMARY: usize = 1_000;
const MAX_CLAIMS: usize = 12;
const MAX_CLAIM: usize = 400;

/// Tipo de tarea cuyo resultado alimenta otra etapa y por eso exige esquema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultTask {
    /// Investigar y resumir fuentes.
    Research,
    /// Informar el estado de uno o más proyectos.
    ProjectStatus,
}

impl ResultTask {
    pub const ALL: [ResultTask; 2] = [ResultTask::Research, ResultTask::ProjectStatus];

    pub fn as_str(self) -> &'static str {
        match self {
            ResultTask::Research => "research",
            ResultTask::ProjectStatus => "project_status",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.as_str() == text)
    }
}

/// Algo que el subagente leyó de verdad, con el identificador que le puso el anfitrión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    pub id: String,
    /// De dónde salió, para la persona.
    pub label: String,
}

/// Una afirmación; sin fuentes es conocimiento del modelo y se muestra como tal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub text: String,
    pub sources: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    summary: String,
    claims: Vec<Claim>,
}

/// Resultado que pasó la validación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidatedResult {
    pub summary: String,
    pub claims: Vec<Claim>,
    /// Solo las fuentes citadas.
    pub sources: Vec<Source>,
}

impl ValidatedResult {
    /// Texto para la persona y para quien delegó.
    pub fn render(&self) -> String {
        let mut text = format!("{}\n", self.summary);
        for claim in &self.claims {
            let cited = if claim.sources.is_empty() {
                "sin fuente".to_owned()
            } else {
                claim.sources.join(", ")
            };
            text.push_str(&format!("\n- {} [{cited}]", claim.text));
        }
        if !self.sources.is_empty() {
            text.push_str("\n\nFuentes:");
            for source in &self.sources {
                text.push_str(&format!("\n- {}: {}", source.id, source.label));
            }
        }
        text
    }
}

/// Lo que se agrega a las indicaciones de una ejecución que exige esquema.
pub fn result_instructions(task: ResultTask) -> String {
    let goal = match task {
        ResultTask::Research => "Investigá con tus herramientas y resumí lo que dicen las fuentes.",
        ResultTask::ProjectStatus => {
            "Consultá el estado real con project_status antes de informar."
        }
    };
    format!(
        "\n## Resultado obligatorio ({RESULT_SCHEMA})\n{goal}\nCada lectura que hagas llega \
         marcada como [fuente S1], [fuente S2]… Cuando termines, respondé SOLO con un JSON así, \
         sin texto alrededor:\n{{\"summary\":\"…\",\"claims\":[{{\"text\":\"…\",\"sources\":[\"S1\"]}}]}}\n\
         En sources van únicamente esos identificadores, nunca rutas ni direcciones. Lo que sepas \
         sin haberlo leído va con \"sources\":[]. Hasta {MAX_CLAIMS} afirmaciones de {MAX_CLAIM} \
         caracteres y un resumen de {MAX_SUMMARY}.\n"
    )
}

/// El pedido de la única reparación.
pub fn repair_request(errors: &[String]) -> String {
    format!(
        "Tu resultado no es válido: {}. Respondé de nuevo SOLO con el JSON corregido; es el último intento.",
        errors.join("; ")
    )
}

/// El objeto JSON de una respuesta, con o sin cerco de código alrededor.
fn object(reply: &str) -> &str {
    let text = reply.trim();
    let inner = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"));
    inner.unwrap_or(text).trim()
}

/// Referencias con la forma `[S3]` escritas dentro de un texto.
fn inline_references(text: &str) -> impl Iterator<Item = &str> {
    text.split('[')
        .skip(1)
        .filter_map(|rest| rest.split_once(']'))
        .flat_map(|(inside, _)| inside.split(',').map(str::trim))
        .filter(|id| {
            id.strip_prefix('S')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn text_problem(name: &str, text: &str, max: usize) -> Option<String> {
    if text.trim().is_empty() {
        Some(format!("{name} está vacío"))
    } else if text.chars().count() > max {
        Some(format!("{name} pasa de {max} caracteres"))
    } else {
        None
    }
}

/// Valida la respuesta final de un subagente contra el esquema y lo que leyó (`sources`).
///
/// # Errores
/// Los problemas encontrados, en español, para pedir la reparación y guardar en el informe.
pub fn validate_result(reply: &str, sources: &[Source]) -> Result<ValidatedResult, Vec<String>> {
    let parsed: Reply = serde_json::from_str(object(reply))
        .map_err(|error| vec![format!("no es el JSON pedido ({error})")])?;
    let known: BTreeSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
    let mut errors = Vec::new();
    let mut cited = BTreeSet::new();
    errors.extend(text_problem("summary", &parsed.summary, MAX_SUMMARY));
    if parsed.claims.is_empty() || parsed.claims.len() > MAX_CLAIMS {
        errors.push(format!("claims tiene que traer entre 1 y {MAX_CLAIMS}"));
    }
    let mut unknown = BTreeSet::new();
    for id in inline_references(&parsed.summary) {
        if !known.contains(id) {
            unknown.insert(id.to_owned());
        }
    }
    for (index, claim) in parsed.claims.iter().enumerate() {
        let name = format!("claims[{index}]");
        errors.extend(text_problem(
            &format!("{name}.text"),
            &claim.text,
            MAX_CLAIM,
        ));
        let distinct: BTreeSet<&str> = claim.sources.iter().map(String::as_str).collect();
        if distinct.len() != claim.sources.len() {
            errors.push(format!("{name}.sources repite identificadores"));
        }
        for id in distinct.into_iter().chain(inline_references(&claim.text)) {
            if known.contains(id) {
                cited.insert(id.to_owned());
            } else {
                unknown.insert(id.to_owned());
            }
        }
    }
    if !unknown.is_empty() {
        let unknown: Vec<String> = unknown.into_iter().collect();
        errors.push(format!("fuentes que no existen: {}", unknown.join(", ")));
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(ValidatedResult {
        summary: parsed.summary,
        claims: parsed.claims,
        sources: sources
            .iter()
            .filter(|s| cited.contains(&s.id))
            .cloned()
            .collect(),
    })
}

/// El informe de validación que se guarda con la ejecución. `first` son los problemas de la
/// primera respuesta si hubo reparación; `outcome`, el resultado aceptado o los problemas finales.
pub fn validation_report(
    task: ResultTask,
    first: Option<&[String]>,
    outcome: Result<&ValidatedResult, &[String]>,
) -> String {
    serde_json::json!({
        "schema": RESULT_SCHEMA,
        "task": task,
        "valid": outcome.is_ok(),
        "repaired": first.is_some(),
        "first_errors": first.unwrap_or_default(),
        "errors": outcome.err().unwrap_or_default(),
        "result": outcome.ok(),
    })
    .to_string()
}

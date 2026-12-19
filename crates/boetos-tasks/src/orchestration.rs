//! Orquestación: agente principal, subagentes, ejecuciones, disparadores y el
//! protocolo de acciones con que un modelo pide cosas al anfitrión.
//!
//! El modelo no tiene herramientas nativas: cuando quiere actuar escribe un
//! bloque cercado ```` ```boetos-action ```` con un JSON. El anfitrión lo
//! interpreta, decide si lo permite y devuelve el resultado como mensaje. El
//! texto del modelo es no confiable: solo puede pedir las acciones de
//! [`Action`], todas internas (sin red, archivos ni procesos).

use serde::{Deserialize, Serialize};

/// Tope de caracteres del prompt de sistema de un agente.
pub const MAX_PROMPT_CHARS: usize = 20_000;
/// Tope de caracteres del objetivo de una ejecución o del prompt de un disparador.
pub const MAX_GOAL_CHARS: usize = 8_000;
/// Tope de acciones atendidas por respuesta del modelo.
pub const MAX_ACTIONS_PER_REPLY: usize = 4;
/// Separación mínima entre dos disparos de un schedule, en segundos.
pub const MIN_INTERVAL_SECS: u64 = 60;
/// Cuántos disparos futuros se revisan para comprobar esa separación.
const GAP_SAMPLES: usize = 64;
/// Eventos que un hook puede escuchar.
pub const HOOK_EVENTS: &[&str] = &[
    "app_started",
    "run_completed",
    "run_failed",
    "conversation_message",
    "cli_finished",
    "cli_failed",
    "cli_stalled",
];

/// Rol de un agente: hay exactamente uno principal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    /// Habla con la persona y coordina.
    Main,
    /// Ejecuta tareas que le delega otro agente.
    Sub,
}

impl AgentRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Sub => "sub",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "main" => Some(Self::Main),
            "sub" => Some(Self::Sub),
            _ => None,
        }
    }
}

/// Agente configurable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub role: AgentRole,
    /// Instrucciones de sistema propias del agente.
    pub system_prompt: String,
    /// Modelo del proveedor configurado; vacío usa el del chat.
    pub model: String,
    /// Vueltas máximas de modelo por ejecución (1–20).
    pub max_steps: u32,
    /// Si puede delegar en otros agentes (el principal siempre).
    pub can_delegate: bool,
}

/// Datos editables de un agente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDraft {
    pub name: String,
    pub system_prompt: String,
    pub model: String,
    pub max_steps: u32,
    pub can_delegate: bool,
}

impl AgentDraft {
    /// Comprueba límites sin tocar la red ni la base.
    pub fn is_valid(&self) -> bool {
        let name = self.name.trim();
        !name.is_empty()
            && name.chars().count() <= 60
            && !name.chars().any(char::is_control)
            && self.system_prompt.chars().count() <= MAX_PROMPT_CHARS
            && !self.system_prompt.contains('\0')
            && self.model.chars().count() <= 200
            && !self.model.chars().any(char::is_control)
            && (1..=20).contains(&self.max_steps)
    }
}

/// Estado de una ejecución.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl RunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// Quién originó una ejecución.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunSource {
    Chat,
    Schedule,
    Hook,
    Delegate,
}

impl RunSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Schedule => "schedule",
            Self::Hook => "hook",
            Self::Delegate => "delegate",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "chat" => Self::Chat,
            "schedule" => Self::Schedule,
            "hook" => Self::Hook,
            "delegate" => Self::Delegate,
            _ => return None,
        })
    }
}

/// Una ejecución de un agente sobre un objetivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub parent_run_id: Option<String>,
    pub source: RunSource,
    pub goal: String,
    pub state: RunState,
    pub result: Option<String>,
    pub error: Option<String>,
    pub steps: u32,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
}

/// Línea del registro observable de una ejecución.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Texto del modelo.
    Model,
    /// Acción pedida por el modelo.
    Action,
    /// Resultado devuelto por el anfitrión.
    Result,
    /// Nota del sistema.
    Note,
}

impl StepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Action => "action",
            Self::Result => "result",
            Self::Note => "note",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "model" => Self::Model,
            "action" => Self::Action,
            "result" => Self::Result,
            "note" => Self::Note,
            _ => return None,
        })
    }
}

/// Paso del registro de una ejecución.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStep {
    pub run_id: String,
    pub ordinal: u32,
    pub kind: StepKind,
    pub text: String,
    pub created_at: u64,
}

/// Tipo de disparador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    /// Periódico.
    Schedule,
    /// Reacciona a un evento interno.
    Hook,
}

/// Quién creó un elemento.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    User,
    Agent,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(Self::User),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

/// Schedule o hook que despierta a un agente con un prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub id: String,
    pub kind: TriggerKind,
    pub name: String,
    pub agent_id: String,
    pub agent_name: String,
    /// Texto que recibe el agente al dispararse; los hooks le agregan el evento.
    pub prompt: String,
    /// Expresión cron de un schedule (5 campos, o 6 con segundos primero); `None` en los hooks.
    pub cron: Option<String>,
    pub event: Option<String>,
    pub enabled: bool,
    /// Sin aprobar no se dispara: lo creado por un agente espera a la persona.
    pub approved: bool,
    pub origin: Origin,
    pub next_run_at: Option<u64>,
    pub last_run_at: Option<u64>,
}

/// Datos para crear un disparador.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerDraft {
    pub kind: TriggerKind,
    pub name: String,
    /// Agente a despertar; `None` usa el principal.
    pub agent_id: Option<String>,
    pub prompt: String,
    /// Expresión cron de un schedule (5 campos, o 6 con segundos primero); `None` en los hooks.
    pub cron: Option<String>,
    pub event: Option<String>,
}

impl TriggerDraft {
    /// Valida forma y límites: el schedule necesita una expresión cron válida que no dispare
    /// más seguido que cada `MIN_INTERVAL_SECS`, el hook un evento conocido, y ninguno puede
    /// traer el campo del otro.
    pub fn is_valid(&self) -> bool {
        let name = self.name.trim();
        let basics = !name.is_empty()
            && name.chars().count() <= 80
            && !name.chars().any(char::is_control)
            && !self.prompt.trim().is_empty()
            && self.prompt.chars().count() <= MAX_GOAL_CHARS
            && !self.prompt.contains('\0');
        let shape = match self.kind {
            TriggerKind::Schedule => {
                self.event.is_none() && self.cron.as_deref().is_some_and(cron_is_acceptable)
            }
            TriggerKind::Hook => {
                self.cron.is_none()
                    && self
                        .event
                        .as_deref()
                        .is_some_and(|e| HOOK_EVENTS.contains(&e))
            }
        };
        basics && shape
    }
}

/// `true` si `expr` es un cron válido que no dispara más seguido que `MIN_INTERVAL_SECS`.
pub fn cron_is_acceptable(expr: &str) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    expr.parse::<crate::CronSchedule>()
        .ok()
        .and_then(|c| c.min_gap_secs(now, GAP_SAMPLES))
        .is_some_and(|gap| gap >= MIN_INTERVAL_SECS)
}

/// Acciones que un modelo puede pedir. Ninguna sale del proceso.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Encarga un objetivo a un subagente (por nombre) y devuelve el id de la ejecución.
    Delegate { agent: String, goal: String },
    /// Lista los agentes disponibles.
    ListAgents,
    /// Lista las ejecuciones recientes.
    ListRuns,
    /// Estado y resultado de una ejecución.
    RunStatus { id: String },
    /// Espera (hasta `timeout_secs`, máximo 120) a que una ejecución termine y devuelve su resultado.
    WaitRun {
        id: String,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Cancela una ejecución en curso.
    CancelRun { id: String },
    /// Crea un subagente (queda utilizable de inmediato; no puede delegar).
    CreateAgent {
        name: String,
        system_prompt: String,
        #[serde(default)]
        model: String,
    },
    /// Propone un schedule; espera aprobación.
    Schedule {
        name: String,
        /// Expresión cron: `"0 9 * * mon-fri"`, o con segundos primero `"1 0 1 * * *"`.
        cron: String,
        prompt: String,
        #[serde(default)]
        agent: Option<String>,
    },
    /// Propone un hook; espera aprobación.
    Hook {
        name: String,
        event: String,
        prompt: String,
        #[serde(default)]
        agent: Option<String>,
    },
    /// Lista los proyectos registrados.
    ListProjects,
    /// Estado de un proyecto: git, archivos tocados hace poco, procesos de herramientas y trabajos.
    ProjectStatus { project: String },
    /// Propone lanzar una herramienta (codex, claude u opencode) en la carpeta de un proyecto; espera aprobación.
    RunCli {
        project: String,
        tool: String,
        prompt: String,
    },
    /// Estado y salida reciente de un trabajo de terminal.
    CliStatus { id: String },
    /// Cancela un trabajo de terminal.
    CancelCli { id: String },
    /// Propone una skill (instrucciones reutilizables); espera aprobación.
    SaveSkill { name: String, instructions: String },
    /// Guarda una memoria persistente. Queda ligada a la conversación en curso.
    Remember {
        category: String,
        title: String,
        content: String,
        /// Días de vida (mínimo 30); ausente es para siempre.
        #[serde(default)]
        keep_days: Option<u32>,
        /// Memorias existentes con las que se relaciona.
        #[serde(default)]
        related: Vec<RelatedMemory>,
    },
    /// Busca memorias por texto y/o categoría.
    Recall {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        category: Option<String>,
    },
    /// Borra una memoria (solo las que ya cumplieron 30 días).
    Forget { id: String },
    /// Aviso del sistema operativo (título y texto cortos).
    Notify { title: String, body: String },
    /// Abre un chat nuevo con un mensaje del agente; con `speak` también lo dice en voz alta.
    NewChat {
        title: String,
        message: String,
        #[serde(default)]
        speak: bool,
    },
    /// Dice un texto en voz alta con el motor de voz configurado.
    Speak { text: String },
    /// Relaciona dos memorias.
    LinkMemories {
        from: String,
        to: String,
        relation: String,
    },
    /// Muestra la conversación de la que salió una memoria, para ver su contexto.
    MemorySource { id: String },
}

/// Relación pedida junto con [`Action::Remember`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RelatedMemory {
    /// Memoria existente.
    pub id: String,
    /// Nombre de la relación.
    pub relation: String,
}

/// Apertura de un bloque de acción.
pub const FENCE: &str = "```boetos-action";

/// Resultado de leer la respuesta de un modelo.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedReply {
    /// Texto sin los bloques de acción, listo para mostrar.
    pub text: String,
    /// Acciones válidas, en orden y hasta [`MAX_ACTIONS_PER_REPLY`].
    pub actions: Vec<Action>,
    /// Bloques presentes pero ilegibles (para avisarle al modelo).
    pub rejected: usize,
}

/// Separa el texto de los bloques ```` ```boetos-action ````.
///
/// Un bloque sin cierre o con JSON inválido cuenta en `rejected` y se quita
/// del texto; las acciones de más allá del tope también se descartan.
pub fn parse_reply(reply: &str) -> ParsedReply {
    let mut parsed = ParsedReply::default();
    let mut rest = reply;
    while let Some(start) = rest.find(FENCE) {
        parsed.text.push_str(&rest[..start]);
        let after = &rest[start + FENCE.len()..];
        let Some(end) = after.find("```") else {
            parsed.rejected += 1;
            rest = "";
            break;
        };
        match serde_json::from_str::<Action>(after[..end].trim()) {
            Ok(action) if parsed.actions.len() < MAX_ACTIONS_PER_REPLY => {
                parsed.actions.push(action)
            }
            _ => parsed.rejected += 1,
        }
        rest = &after[end + 3..];
    }
    parsed.text.push_str(rest);
    parsed.text = parsed.text.trim().to_owned();
    parsed
}

/// Descripción de las acciones para el prompt de sistema.
///
/// `can_delegate` agrega las que involucran a otros agentes.
pub fn action_help(can_delegate: bool) -> String {
    let mut help = String::from(
        "Para actuar escribí un bloque con este formato exacto (uno por acción, el JSON en una sola línea):\n\
```boetos-action\n{\"action\":\"...\", ...}\n```\n\
El sistema ejecuta el bloque y te contesta con el resultado; recién entonces respondé a la persona. \
Nunca afirmes haber hecho algo sin haber recibido el resultado.\n\
Acciones:\n\
- list_runs · run_status {\"id\"} · list_agents\n\
- list_projects · project_status {\"project\"}: mirá la carpeta de un proyecto (git, archivos tocados hace poco, herramientas corriendo) para saber si pasa algo.\n- run_cli {\"project\",\"tool\":\"codex|claude|opencode\",\"prompt\"}: proponé encargarle trabajo a una herramienta de terminal dentro de la carpeta del proyecto; espera aprobación. Seguila con cli_status {\"id\"} y cancelala con cancel_cli {\"id\"}.\n- remember {\"category\":\"preference|fact|person|project|decision|procedure|other\",\"title\",\"content\",\"keep_days\"?(>=30; sin él es para siempre),\"related\"?:[{\"id\",\"relation\"}]}: guardá en la memoria persistente lo que valga la pena recordar entre conversaciones (gustos, datos, decisiones). recall {\"query\"?,\"category\"?}: buscá antes de preguntar algo que ya pudiste aprender. forget {\"id\"}: borrá una memoria vieja (solo con 30 días o más). link_memories {\"from\",\"to\",\"relation\"}: relacioná dos memorias. memory_source {\"id\"}: mirá la conversación de la que salió una memoria para ver su contexto.\n- notify {\"title\",\"body\"}: mostrá un aviso del sistema operativo (para algo que la persona debe ver aunque no mire el chat). new_chat {\"title\",\"message\",\"speak\"?:true}: abrí un chat nuevo con un mensaje tuyo; con speak además se lee en voz alta. speak {\"text\"}: decí algo en voz alta, solo si de verdad hace falta (la persona puede no estar mirando).\n- save_skill {\"name\",\"instructions\"}: guardá instrucciones reutilizables cuando falles o descubras una forma mejor de hacer algo; esperan aprobación.\n\
- schedule {\"name\",\"cron\",\"prompt\",\"agent\"?}: repetí algo según una expresión cron local de 5 campos (min hora día mes díaSemana, p. ej. \"0 9 * * mon-fri\") o de 6 con segundos primero; no se acepta más seguido que cada 60 s; espera aprobación.\n\
- hook {\"name\",\"event\",\"prompt\",\"agent\"?}: reaccioná a un evento (app_started, run_completed, run_failed, conversation_message); espera aprobación.\n",
    );
    if can_delegate {
        help.push_str(
            "- delegate {\"agent\",\"goal\"}: encargá una tarea a un subagente por nombre; seguila con run_status o esperala con wait_run {\"id\",\"timeout_secs\"?}.\n\
- cancel_run {\"id\"} · create_agent {\"name\",\"system_prompt\",\"model\"?}\n",
        );
    }
    help
}

/// Filtro para mostrar el texto de un modelo en vivo sin dejar ver los
/// bloques de acción: retiene lo que podría ser el comienzo de uno.
#[derive(Debug, Default)]
pub struct FenceFilter {
    buffer: String,
    sent: usize,
    fenced: bool,
}

impl FenceFilter {
    /// Recibe un fragmento y devuelve lo que ya es seguro mostrar.
    pub fn push(&mut self, chunk: &str) -> Option<String> {
        if self.fenced {
            return None;
        }
        self.buffer.push_str(chunk);
        let safe = if let Some(at) = self.buffer.find(FENCE) {
            self.fenced = true;
            at
        } else {
            let hold = (1..FENCE.len())
                .rev()
                .find(|k| self.buffer.ends_with(&FENCE[..*k]))
                .unwrap_or(0);
            self.buffer.len() - hold
        };
        let safe = safe.max(self.sent);
        let out = self.buffer[self.sent..safe].to_owned();
        self.sent = safe;
        (!out.is_empty()).then_some(out)
    }

    /// Al terminar el fragmento final: lo retenido que no resultó ser un bloque.
    pub fn finish(&mut self) -> Option<String> {
        if self.fenced {
            return None;
        }
        let out = self.buffer[self.sent..].to_owned();
        self.sent = self.buffer.len();
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_has_no_actions() {
        let parsed = parse_reply("Hola, ¿en qué te ayudo?");
        assert_eq!(parsed.text, "Hola, ¿en qué te ayudo?");
        assert!(parsed.actions.is_empty());
        assert_eq!(parsed.rejected, 0);
    }

    #[test]
    fn actions_are_extracted_and_removed_from_the_text() {
        let reply = "Voy.\n```boetos-action\n{\"action\":\"delegate\",\"agent\":\"Investigador\",\"goal\":\"buscar\"}\n```\nListo?";
        let parsed = parse_reply(reply);
        assert_eq!(parsed.text, "Voy.\n\nListo?");
        assert_eq!(
            parsed.actions,
            vec![Action::Delegate {
                agent: "Investigador".into(),
                goal: "buscar".into()
            }]
        );
    }

    #[test]
    fn malformed_unknown_and_unterminated_blocks_are_rejected() {
        let parsed = parse_reply(
            "a ```boetos-action\n{no json}\n``` b ```boetos-action\n{\"action\":\"rm_rf\"}\n``` c",
        );
        assert!(parsed.actions.is_empty());
        assert_eq!(parsed.rejected, 2);
        let open = parse_reply("x ```boetos-action\n{\"action\":\"list_runs\"}");
        assert!(open.actions.is_empty());
        assert_eq!((open.rejected, open.text.as_str()), (1, "x"));
    }

    #[test]
    fn extra_actions_beyond_the_cap_are_dropped() {
        let block = "```boetos-action\n{\"action\":\"list_runs\"}\n```\n";
        let parsed = parse_reply(&block.repeat(MAX_ACTIONS_PER_REPLY + 2));
        assert_eq!(parsed.actions.len(), MAX_ACTIONS_PER_REPLY);
        assert_eq!(parsed.rejected, 2);
    }

    #[test]
    fn trigger_drafts_need_the_right_shape() {
        let schedule = TriggerDraft {
            kind: TriggerKind::Schedule,
            name: "diario".into(),
            agent_id: None,
            prompt: "resumí".into(),
            cron: Some("0 9 * * mon-fri".into()),
            event: None,
        };
        assert!(schedule.is_valid());
        assert!(
            !TriggerDraft {
                cron: Some("*/10 * * * * *".into()),
                ..schedule.clone()
            }
            .is_valid()
        );
        assert!(
            !TriggerDraft {
                event: Some("run_failed".into()),
                ..schedule.clone()
            }
            .is_valid()
        );
        let hook = TriggerDraft {
            kind: TriggerKind::Hook,
            cron: None,
            event: Some("run_failed".into()),
            ..schedule.clone()
        };
        assert!(hook.is_valid());
        assert!(
            !TriggerDraft {
                event: Some("rm".into()),
                ..hook
            }
            .is_valid()
        );
    }

    #[test]
    fn the_filter_hides_action_blocks_even_when_split_across_chunks() {
        let mut filter = FenceFilter::default();
        let mut shown = String::new();
        for chunk in [
            "Voy a ",
            "hacerlo ``",
            "`boetos-",
            "action\n{\"action\":\"list_runs\"}\n```",
        ] {
            shown.push_str(&filter.push(chunk).unwrap_or_default());
        }
        shown.push_str(&filter.finish().unwrap_or_default());
        assert_eq!(shown, "Voy a hacerlo ");
        let mut other = FenceFilter::default();
        let mut text = other.push("uso ``` de código y `").unwrap_or_default();
        text.push_str(&other.finish().unwrap_or_default());
        assert_eq!(text, "uso ``` de código y `");
    }

    #[test]
    fn agent_drafts_respect_their_limits() {
        let draft = AgentDraft {
            name: "Investigador".into(),
            system_prompt: "Buscá".into(),
            model: String::new(),
            max_steps: 6,
            can_delegate: false,
        };
        assert!(draft.is_valid());
        assert!(
            !AgentDraft {
                name: " ".into(),
                ..draft.clone()
            }
            .is_valid()
        );
        assert!(
            !AgentDraft {
                max_steps: 0,
                ..draft.clone()
            }
            .is_valid()
        );
        assert!(
            !AgentDraft {
                max_steps: 21,
                ..draft
            }
            .is_valid()
        );
    }
}

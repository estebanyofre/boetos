//! Orquestación: agente principal, subagentes, ejecuciones, disparadores y el
//! protocolo de acciones con que un modelo pide cosas al anfitrión.
//!
//! Cuando un modelo quiere actuar pide una [`Action`]: con un bloque cercado
//! ```` ```boetos-action ```` con un JSON o, si el proveedor lo permite, con una
//! llamada a función nativa. Las dos vías pasan por [`crate::decode_action`]; el
//! anfitrión decide si lo permite y devuelve el resultado. Lo que escribe el
//! modelo es no confiable. Qué hace cada acción está en el catálogo
//! (`action_catalog.rs`).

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
    /// Perfil con el que corre; vacío, ninguno. Con perfil, su modelo manda sobre `model`.
    pub profile_id: String,
}

/// Datos editables de un agente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDraft {
    pub name: String,
    pub system_prompt: String,
    pub model: String,
    pub max_steps: u32,
    pub can_delegate: bool,
    /// Vacío o el id de un perfil. Que exista y sea admisible se comprueba al ejecutar.
    pub profile_id: String,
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
            && (self.profile_id.is_empty() || crate::is_profile_id(&self.profile_id))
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

/// Con qué permiso actúa una ejecución y dónde deja sus tarjetas.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunAuthority {
    /// Chat del que salió: manda su nivel vigente y ahí van las tarjetas.
    pub conversation_id: Option<String>,
    /// Nivel si no hay chat, o si se borra.
    pub approval: crate::ApprovalLevel,
}

/// Una ejecución de un agente sobre un objetivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub parent_run_id: Option<String>,
    /// Chat del que salió o donde dejó sus tarjetas.
    pub conversation_id: Option<String>,
    pub source: RunSource,
    /// Origen inicial, heredado del padre. Una delegación que nace en el chat tiene raíz `Chat`.
    pub root_source: RunSource,
    pub goal: String,
    pub state: RunState,
    pub result: Option<String>,
    pub error: Option<String>,
    pub steps: u32,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    /// Familia del proveedor y modelo; `None` si todavía no lo llamó o es anterior al registro.
    pub provider: Option<String>,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Parte de los tokens se calculó porque el proveedor no los informó.
    pub tokens_estimated: bool,
    /// Perfil y nivel de razonamiento con los que corrió; `None` sin perfil.
    pub profile_id: Option<String>,
    pub reasoning: Option<String>,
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
    /// Vencimiento pendiente de admisión y último motivo por el que no entró.
    pub pending_at: Option<u64>,
    /// Último instante excluido de admisión, en segundos Unix.
    pub pending_until: Option<u64>,
    pub pending_reason: Option<String>,
    /// Hora Unix del último vencimiento abandonado y motivo.
    pub last_skip_at: Option<u64>,
    pub last_skip_reason: Option<String>,
    /// Nivel con el que corre cada disparo.
    pub approval: crate::ApprovalLevel,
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
    /// Nivel con el que va a correr.
    #[serde(default)]
    pub approval: crate::ApprovalLevel,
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

/// Acciones que un modelo puede pedir. Las de archivos y comandos obran en la carpeta del
/// proyecto del chat; el resto no sale del proceso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Archivos de la carpeta del proyecto del chat (un nivel).
    ListFiles {
        #[serde(default)]
        path: String,
    },
    /// Busca un texto en los archivos del proyecto del chat.
    SearchFiles {
        query: String,
        #[serde(default)]
        path: String,
    },
    /// Lee el texto de una página web pública en un chat.
    ReadPage { url: String },
    /// Busca candidatos en el servicio que configuró la persona.
    WebSearch { query: String },
    /// Busca datos en mensajes de chats anteriores, con su origen.
    SearchChats { query: String },
    /// Lee un archivo del proyecto del chat.
    ReadFile {
        path: String,
        #[serde(default)]
        from_line: Option<u32>,
    },
    /// Crea o reemplaza un archivo del proyecto del chat.
    WriteFile { path: String, content: String },
    /// Reemplaza un fragmento de un archivo del proyecto del chat.
    EditFile {
        path: String,
        old: String,
        new: String,
    },
    /// Ejecuta un comando en la carpeta del proyecto del chat.
    RunCommand {
        command: String,
        #[serde(default)]
        timeout_secs: Option<u32>,
    },
    /// Pide que se le ofrezca otro grupo de acciones ([`crate::ActionGroup`]). Sin efectos.
    LoadActions { group: String },
    /// Encarga un objetivo a un subagente (por nombre) y devuelve el id de la ejecución.
    Delegate {
        agent: String,
        goal: String,
        /// Si el resultado alimenta otra etapa, su tipo ([`crate::ResultTask`]).
        #[serde(default)]
        task: Option<String>,
    },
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
        /// Para una sola tarea: admite una ejecución y al terminar deja de figurar.
        #[serde(default)]
        temporary: bool,
    },
    /// Crea un schedule.
    Schedule {
        name: String,
        /// Expresión cron: `"0 9 * * mon-fri"`, o con segundos primero `"1 0 1 * * *"`.
        cron: String,
        prompt: String,
        #[serde(default)]
        agent: Option<String>,
    },
    /// Crea un hook.
    Hook {
        name: String,
        event: String,
        prompt: String,
        #[serde(default)]
        agent: Option<String>,
    },
    /// Lista los proyectos registrados.
    ListProjects,
    /// Estado de un proyecto: git y archivos tocados hace poco.
    ProjectStatus { project: String },
    /// Guarda una skill (instrucciones reutilizables) o reemplaza la de un agente con ese
    /// nombre; queda activa.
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
    /// Recordatorio de una sola vez, a una hora local `AAAA-MM-DD HH:MM`.
    Remind { at: String, text: String },
    /// Lista los recordatorios pendientes.
    ListReminders,
    /// Cancela un recordatorio pendiente.
    CancelReminder { id: u32 },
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
    /// Le hace a la persona un bloque de preguntas con opciones y termina la vuelta;
    /// las respuestas llegan juntas en el próximo mensaje. Solo dentro de un chat.
    AskUser { questions: Vec<AskedQuestion> },
    /// Pide ver la pantalla y termina la vuelta: el anfitrión no captura nada, deja una tarjeta
    /// y la persona decide con su botón, también en Automático. Solo dentro de un chat.
    RequestScreen { reason: String },
    /// Lee los elementos de la ventana de un programa autorizado (ADR-0038).
    LookAtProgram { program: String },
    /// Clic en el elemento de una mirada.
    ClickElement { look: String, element: u32 },
    /// Escribe en el elemento de una mirada.
    TypeText {
        look: String,
        element: u32,
        text: String,
    },
    /// Abre una dirección en el navegador controlado (ADR-0041).
    OpenPage { url: String },
    /// Vuelve a mirar la página abierta.
    LookAtPage,
    /// Clic en un elemento de la última mirada de la página.
    ClickPage { element: u32 },
    /// Escribe en un campo de la página; nunca en uno de contraseña.
    TypeInPage { element: u32, text: String },
    /// Completa la clave guardada del sitio abierto. Siempre con tarjeta.
    LoginPage,
    /// Deja una tarjeta para que la persona escriba y guarde la clave del sitio abierto.
    SaveLogin,
    /// Manda un mensaje a un contacto (ADR-0040). Siempre con tarjeta, también en Automático.
    MessageContact {
        contact: String,
        text: String,
        /// Horarios propuestos, separados por `;`.
        #[serde(default)]
        options: String,
    },
    /// Lee ajustes de la app (todos si `ids` está vacío) con sus valores permitidos.
    GetSettings {
        #[serde(default)]
        ids: Vec<String>,
    },
    /// Cambia un ajuste. Los inofensivos rigen ya (con «Deshacer»); los sensibles
    /// piden confirmación a la persona en el chat y terminan la vuelta.
    ChangeSetting {
        id: String,
        value: serde_json::Value,
    },
    /// Abre una pestaña de Ajustes (p. ej. para que la persona cargue una clave).
    OpenSettings { tab: String },
    /// Lista los servidores MCP registrados y sus herramientas.
    ListMcpServers,
    /// Registra un servidor MCP (local con `command`, o remoto con `url`).
    AddMcpServer {
        name: String,
        #[serde(default)]
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// Variables de entorno no secretas.
        #[serde(default)]
        env: std::collections::BTreeMap<String, String>,
        /// Nombres de variables secretas: la persona carga los valores en la tarjeta.
        #[serde(default)]
        secrets: Vec<String>,
        #[serde(default)]
        url: Option<String>,
        /// Permisos OAuth de un remoto que pide iniciar sesión.
        #[serde(default)]
        oauth_scopes: Vec<String>,
        /// Uno local puede conectarse a internet; sin indicarlo, sí.
        #[serde(default)]
        internet: Option<bool>,
        /// Carpetas que uno local puede leer.
        #[serde(default)]
        read_folders: Vec<String>,
        /// Carpetas que uno local puede leer y modificar.
        #[serde(default)]
        write_folders: Vec<String>,
        /// Para qué lo quiere el agente (se muestra a la persona).
        #[serde(default)]
        why: String,
    },
    /// Quita un servidor MCP.
    RemoveMcpServer { id: String },
    /// Pide a la persona iniciar sesión otra vez en un servidor remoto.
    SignInMcpServer { id: String },
    /// Lista las skills que publican los servidores asignados (o uno).
    ListMcpSkills {
        #[serde(default)]
        server: Option<String>,
    },
    /// Carga una skill de un servidor, o uno de sus archivos. La primera vez, y cada vez que
    /// cambia, pide la aprobación de la persona.
    LoadMcpSkill {
        server: String,
        uri: String,
        #[serde(default)]
        file: Option<String>,
    },
    /// Habilita o deshabilita una herramienta de un servidor.
    SetMcpTool {
        server: String,
        tool: String,
        enabled: bool,
    },
    /// Lista las herramientas MCP que puede usar (habilitadas y asignadas al agente principal).
    /// Con `tool` devuelve la ficha completa de una.
    ListMcpTools {
        #[serde(default)]
        server: Option<String>,
        #[serde(default)]
        tool: Option<String>,
    },
    /// Llama a una herramienta MCP.
    CallMcpTool {
        server: String,
        tool: String,
        #[serde(default)]
        arguments: serde_json::Value,
    },
    /// Busca componentes del catálogo de workflows por palabras (en español o
    /// inglés). Sin consulta devuelve el núcleo de siempre visible. Con
    /// `category: "template"` devuelve plantillas de workflow completas.
    FindComponents {
        #[serde(default)]
        query: String,
        #[serde(default)]
        category: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Ficha completa de un componente: esquemas, puertos, ejemplo y riesgo.
    DescribeComponent {
        #[serde(rename = "type")]
        type_id: String,
    },
    /// Valida una definición de workflow sin guardarla; los errores traen la
    /// ruta exacta para corregirlos.
    ValidateWorkflow { definition: serde_json::Value },
    /// Ensaya un workflow sin ningún efecto (por `id` guardado o por
    /// `definition` del pedido). `mocks` fija la salida de nodos puntuales.
    DryRunWorkflow {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        definition: Option<serde_json::Value>,
        #[serde(default)]
        inputs: Option<serde_json::Value>,
        #[serde(default)]
        mocks: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    },
    /// Propone un workflow: queda en borrador y la persona lo aprueba en una
    /// tarjeta del chat. `summary` es el resumen del agente para ella.
    ProposeWorkflow {
        definition: serde_json::Value,
        summary: String,
    },
    /// Lista los workflows guardados con su estado.
    ListWorkflows,
    /// Ejecuta ahora un workflow activo (el disparador `trigger.agent`).
    RunWorkflow {
        id: String,
        #[serde(default)]
        inputs: Option<serde_json::Value>,
    },
    /// Historial reciente de un workflow, con el estado de cada run.
    WorkflowRuns {
        id: String,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Pausa un workflow: deja de dispararse solo hasta que se reactive.
    PauseWorkflow { id: String },
}

/// Pregunta tal como la escribe el modelo en [`Action::AskUser`]; se normaliza
/// con [`normalize_questions`] antes de mostrarla.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedQuestion {
    /// Título corto (etiqueta del paso).
    #[serde(default)]
    pub header: String,
    /// La pregunta en sí.
    pub question: String,
    /// Contexto o aclaración opcional.
    #[serde(default)]
    pub description: String,
    /// `true` si se pueden elegir varias opciones.
    #[serde(default)]
    pub multiple: bool,
    /// Respuestas posibles (sin la de texto libre: la agrega el anfitrión).
    pub options: Vec<AskedOption>,
}

/// Respuesta posible de una [`AskedQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedOption {
    /// Texto de la respuesta.
    pub label: String,
    /// Qué implica elegirla (opcional).
    #[serde(default)]
    pub description: String,
}

/// Tope de preguntas por bloque.
pub const MAX_QUESTIONS: usize = 6;
/// Mínimo de opciones por pregunta, sin contar la de texto libre.
pub const MIN_QUESTION_OPTIONS: usize = 2;
/// Tope de opciones por pregunta, sin contar la de texto libre.
pub const MAX_QUESTION_OPTIONS: usize = 6;
/// Apertura del bloque de preguntas que el anfitrión guarda en el mensaje del asistente.
pub const QUESTIONS_FENCE: &str = "```boetos-questions";
/// Apertura del bloque con las respuestas que el panel guarda en el mensaje de la persona.
pub const ANSWERS_FENCE: &str = "```boetos-answers";
/// Apertura del bloque con un pedido de captura de pantalla.
pub const LESSON_FENCE: &str = "```boetos-lesson";
pub const BRIEFING_FENCE: &str = "```boetos-briefing";
pub const CAPTURE_FENCE: &str = "```boetos-capture";
/// Id de la opción de texto libre, siempre la última de cada pregunta.
pub const FREE_OPTION_ID: &str = "other";
/// Apertura del bloque de una propuesta que espera la decisión de la persona.
pub const PROPOSAL_FENCE: &str = "```boetos-proposal";
/// Apertura del bloque de un cambio ya aplicado, con «Deshacer».
pub const CHANGE_FENCE: &str = "```boetos-change";
/// Apertura del bloque con la decisión que el panel guarda en el mensaje de la persona.
pub const RESOLUTION_FENCE: &str = "```boetos-resolution";
/// Bloque de fuentes web verificadas por el anfitrión.
pub const SOURCES_FENCE: &str = "```boetos-sources";
/// Fuentes de la recuperación de chats construidas exclusivamente por el host.
pub const CHAT_MEMORY_FENCE: &str = "```boetos-chat-memory";

/// Una línea «etiqueta: valor» de una propuesta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalRow {
    pub label: String,
    pub value: String,
}

/// Propuesta que el agente le hace a la persona en el chat: se guarda dentro del mensaje
/// del asistente y el panel la dibuja como una tarjeta con botones. Lo que se decide lo
/// resuelve el anfitrión, no el modelo. `kind` identifica qué se aplica al aprobar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalBlock {
    /// Identificador de la propuesta; la decisión lo cita.
    pub id: String,
    /// `setting`, `mcp_add`, `mcp_remove`, `mcp_tool`, `mcp_call`, `mcp_skill`, `action` o
    /// `computer` (clic o escritura en un programa), `contact` (mensaje a otra persona), `browser` (en el navegador
    /// controlado) o `login` (guardar una clave).
    pub kind: String,
    pub title: String,
    pub rows: Vec<ProposalRow>,
    /// Aviso de riesgo, vacío si no hay.
    pub warning: String,
    /// Nombres de variables secretas cuyo valor debe escribir la persona en la tarjeta.
    pub secrets: Vec<String>,
    /// Si no es `None`, la tarjeta ofrece la casilla «dejar que el agente use este servidor»
    /// con ese valor inicial.
    pub assign: Option<bool>,
    /// Botones, en orden: `apply`, `once`, `always`, `reject`.
    pub buttons: Vec<String>,
}

/// Cambio de un ajuste ya aplicado; el panel ofrece «Deshacer».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeBlock {
    pub id: String,
    pub title: String,
    pub from: String,
    pub to: String,
}

/// Serializa un bloque en una línea con las comillas invertidas escapadas, para que ningún
/// texto cierre el bloque antes de tiempo.
fn fenced<T: Serialize>(fence: &str, value: &T) -> String {
    let json = serde_json::to_string(value)
        .unwrap_or_else(|_| "{}".into())
        .replace('`', "\\u0060");
    format!("{fence}\n{json}\n```")
}

/// Escribe las direcciones finales leídas por el anfitrión en un bloque visible.
pub fn sources_fence(addresses: &[String]) -> String {
    fenced(SOURCES_FENCE, &addresses)
}

/// Bloque cercado de una propuesta, listo para guardar en el mensaje del asistente.
pub fn proposal_fence(block: &ProposalBlock) -> String {
    fenced(PROPOSAL_FENCE, block)
}

/// El `id` de la propuesta que lleva un bloque armado por [`proposal_fence`]; `None` si el
/// bloque es de otra clase o no se entiende.
pub fn proposal_id(fence: &str) -> Option<String> {
    let json = fence.strip_prefix(PROPOSAL_FENCE)?.strip_suffix("```")?;
    let block: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    block.get("id")?.as_str().map(str::to_owned)
}

/// Bloque cercado de un cambio aplicado.
pub fn change_fence(block: &ChangeBlock) -> String {
    fenced(CHANGE_FENCE, block)
}

/// Bloque de preguntas normalizado: es lo que se guarda (como JSON dentro de
/// [`QUESTIONS_FENCE`]) y lo que el panel dibuja.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionBlock {
    /// Identificador del bloque; las respuestas lo citan.
    pub id: String,
    /// Entre 1 y [`MAX_QUESTIONS`] preguntas, en orden.
    pub questions: Vec<BlockQuestion>,
}

/// Pregunta de un [`QuestionBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockQuestion {
    /// `q1`, `q2`… en orden.
    pub id: String,
    /// Título corto; puede quedar vacío (el panel muestra «Pregunta N»).
    pub header: String,
    pub question: String,
    pub description: String,
    pub multiple: bool,
    /// Opciones del modelo y, al final, la de texto libre (`free: true`).
    pub options: Vec<BlockOption>,
}

/// Opción de una [`BlockQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockOption {
    /// `a1`, `a2`… o [`FREE_OPTION_ID`] para la de texto libre.
    pub id: String,
    /// Vacío en la de texto libre: el panel pone el texto en el idioma de la persona.
    pub label: String,
    pub description: String,
    /// `true` solo en la última opción, la de texto libre.
    pub free: bool,
}

/// Recorta a `max` caracteres (no bytes) y quita espacios de los bordes.
fn clip_chars(text: &str, max: usize) -> String {
    text.trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `true` si la opción es una «Otra» que el modelo escribió por su cuenta: la
/// reemplaza la de texto libre que agrega el anfitrión.
fn is_other_label(label: &str) -> bool {
    let simple = label
        .trim()
        .trim_end_matches(['.', ':', '…'])
        .to_lowercase();
    matches!(
        simple.as_str(),
        "otra"
            | "otro"
            | "otra respuesta"
            | "otra opción"
            | "otra opcion"
            | "otra cosa"
            | "other"
            | "other answer"
            | "something else"
    ) || simple.starts_with("otra (")
        || simple.starts_with("otro (")
        || simple.starts_with("other (")
}

/// Valida y normaliza un pedido de [`Action::AskUser`].
///
/// Existe porque el texto del modelo no es confiable: recorta largos, quita las
/// opciones vacías, repetidas o «Otra» escritas por el modelo, asigna ids y
/// agrega siempre al final la opción de texto libre. `id` identifica el bloque
/// (lo genera el anfitrión; no vacío). Devuelve el bloque listo para guardar, o
/// un mensaje en español para el modelo si el pedido no cumple los topes
/// (1 a [`MAX_QUESTIONS`] preguntas, [`MIN_QUESTION_OPTIONS`] a
/// [`MAX_QUESTION_OPTIONS`] opciones válidas por pregunta).
pub fn normalize_questions(
    id: &str,
    questions: Vec<AskedQuestion>,
) -> Result<QuestionBlock, String> {
    if questions.is_empty() || questions.len() > MAX_QUESTIONS {
        return Err(format!(
            "ask_user necesita entre 1 y {MAX_QUESTIONS} preguntas."
        ));
    }
    let mut out = Vec::with_capacity(questions.len());
    for (index, asked) in questions.into_iter().enumerate() {
        let number = index + 1;
        let question = clip_chars(&asked.question, 300);
        if question.is_empty() {
            return Err(format!("La pregunta {number} está vacía."));
        }
        let mut options: Vec<BlockOption> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for option in asked.options {
            let label = clip_chars(&option.label, 120);
            let key = label.to_lowercase();
            if label.is_empty() || is_other_label(&label) || seen.contains(&key) {
                continue;
            }
            seen.push(key);
            options.push(BlockOption {
                id: format!("a{}", options.len() + 1),
                label,
                description: clip_chars(&option.description, 300),
                free: false,
            });
        }
        if options.len() < MIN_QUESTION_OPTIONS || options.len() > MAX_QUESTION_OPTIONS {
            return Err(format!(
                "La pregunta {number} necesita entre {MIN_QUESTION_OPTIONS} y {MAX_QUESTION_OPTIONS} opciones distintas (sin contar «Otra»: la agrega el sistema)."
            ));
        }
        options.push(BlockOption {
            id: FREE_OPTION_ID.into(),
            label: String::new(),
            description: String::new(),
            free: true,
        });
        out.push(BlockQuestion {
            id: format!("q{number}"),
            header: clip_chars(&asked.header, 30),
            question,
            description: clip_chars(&asked.description, 400),
            multiple: asked.multiple,
            options,
        });
    }
    Ok(QuestionBlock {
        id: id.to_owned(),
        questions: out,
    })
}

/// Bloque cercado con el JSON del bloque de preguntas, para guardarlo dentro
/// del mensaje del asistente (el panel lo reconoce por [`QUESTIONS_FENCE`]).
///
/// Las comillas invertidas se escapan como secuencia Unicode de JSON (barra
/// invertida, u0060) para que ningún texto pueda
/// cerrar el bloque antes de tiempo; el JSON sigue siendo equivalente.
pub fn questions_fence(block: &QuestionBlock) -> String {
    let json = serde_json::to_string(block)
        .unwrap_or_else(|_| "{}".into())
        .replace('`', "\\u0060");
    format!("{QUESTIONS_FENCE}\n{json}\n```")
}

/// El bloque «Aprendí…»; solo lo escribe el anfitrión.
pub fn lesson_fence(lesson: &serde_json::Value) -> String {
    fenced(LESSON_FENCE, lesson)
}

/// El bloque de tarjetas del resumen de la mañana; solo lo escribe el anfitrión.
pub fn briefing_fence(cards: &serde_json::Value) -> String {
    fenced(BRIEFING_FENCE, cards)
}

/// El bloque de un pedido de captura, como se guarda en el mensaje del asistente.
pub fn capture_fence(reason: &str) -> String {
    let reason: String = reason.chars().take(300).collect();
    let json = serde_json::json!({ "reason": reason })
        .to_string()
        .replace('`', "\\u0060");
    format!("{CAPTURE_FENCE}\n{json}\n```")
}

/// Desarma los bloques reservados (preguntas y respuestas) que el modelo haya
/// escrito por su cuenta, para que solo el anfitrión pueda crearlos: el panel
/// los mostraría como formularios. Quedan como código común (```` ```text ````).
pub fn neutralize_reserved_fences(text: &str) -> String {
    text.replace(QUESTIONS_FENCE, "```text")
        .replace(ANSWERS_FENCE, "```text")
        .replace(CAPTURE_FENCE, "```text")
        .replace(BRIEFING_FENCE, "```text")
        .replace(LESSON_FENCE, "```text")
        .replace(PROPOSAL_FENCE, "```text")
        .replace(CHANGE_FENCE, "```text")
        .replace(crate::FILES_FENCE, "```text")
        .replace(crate::IMAGES_FENCE, "```text")
        .replace(RESOLUTION_FENCE, "```text")
        .replace(SOURCES_FENCE, "```text")
        .replace(CHAT_MEMORY_FENCE, "```text")
}

/// Relación pedida junto con [`Action::Remember`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Bloques presentes que no se atienden: ilegibles o de más allá del tope.
    pub rejected: usize,
    /// Por qué se descartó cada uno de esos bloques, en orden.
    pub problems: Vec<crate::ActionProblem>,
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
            parsed.problems.push(crate::ActionProblem {
                action: None,
                detail: "Un bloque de acción quedó sin cerrar con ```.".into(),
                malformed: true,
            });
            rest = "";
            break;
        };
        match decode_block(after[..end].trim()) {
            Ok(_) if parsed.actions.len() >= MAX_ACTIONS_PER_REPLY => {
                parsed.problems.push(crate::ActionProblem::over_cap());
            }
            Ok(action) => parsed.actions.push(action),
            Err(problem) => parsed.problems.push(problem),
        }
        rest = &after[end + 3..];
    }
    parsed.text.push_str(rest);
    parsed.text = parsed.text.trim().to_owned();
    parsed.rejected = parsed.problems.len();
    parsed
}

/// Lee el JSON de un bloque: el campo `action` y, al lado, sus parámetros.
fn decode_block(text: &str) -> Result<Action, crate::ActionProblem> {
    let unreadable = |detail: String| crate::ActionProblem {
        action: None,
        detail,
        malformed: true,
    };
    let mut value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        unreadable(format!(
            "Un bloque de acción no es JSON válido (línea {}, columna {}).",
            e.line(),
            e.column()
        ))
    })?;
    let name = value
        .as_object_mut()
        .and_then(|map| map.remove("action"))
        .and_then(|name| name.as_str().map(str::to_owned))
        .ok_or_else(|| unreadable("Un bloque de acción no tiene el campo «action».".into()))?;
    crate::decode_action(&name, value)
}

/// Filtro para mostrar el texto de un modelo en vivo: no deja ver los bloques
/// de acción y desarma los reservados ([`neutralize_reserved_fences`]), que el
/// panel dibujaría como tarjetas. Retiene lo que podría ser el comienzo de uno.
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
            let hold = [
                FENCE,
                QUESTIONS_FENCE,
                ANSWERS_FENCE,
                CAPTURE_FENCE,
                PROPOSAL_FENCE,
                CHANGE_FENCE,
                RESOLUTION_FENCE,
                SOURCES_FENCE,
                CHAT_MEMORY_FENCE,
            ]
            .iter()
            .filter_map(|fence| {
                (1..fence.len())
                    .rev()
                    .find(|k| self.buffer.ends_with(&fence[..*k]))
            })
            .max()
            .unwrap_or(0);
            self.buffer.len() - hold
        };
        let safe = safe.max(self.sent);
        let out = neutralize_reserved_fences(&self.buffer[self.sent..safe]);
        self.sent = safe;
        (!out.is_empty()).then_some(out)
    }

    /// Al terminar el fragmento final: lo retenido que no resultó ser un bloque.
    pub fn finish(&mut self) -> Option<String> {
        if self.fenced {
            return None;
        }
        let out = neutralize_reserved_fences(&self.buffer[self.sent..]);
        self.sent = self.buffer.len();
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_mcp_actions_parse_with_their_defaults() {
        let reply = concat!(
            "```boetos-action\n{\"action\":\"change_setting\",\"id\":\"sounds.on\",\"value\":false}\n```\n",
            "```boetos-action\n{\"action\":\"add_mcp_server\",\"name\":\"Git\",\"command\":\"uvx\",",
            "\"args\":[\"mcp-server-git\"],\"secrets\":[\"TOKEN\"]}\n```\n",
            "```boetos-action\n{\"action\":\"call_mcp_tool\",\"server\":\"Git\",\"tool\":\"status\"}\n```\n",
            "```boetos-action\n{\"action\":\"list_mcp_servers\"}\n```"
        );
        let parsed = parse_reply(reply);
        assert_eq!(parsed.rejected, 0);
        assert_eq!(parsed.actions.len(), 4);
        assert!(matches!(
            &parsed.actions[0],
            Action::ChangeSetting { id, value } if id == "sounds.on" && *value == serde_json::json!(false)
        ));
        assert!(matches!(
            &parsed.actions[1],
            Action::AddMcpServer { name, url: None, secrets, env, .. }
                if name == "Git" && secrets == &["TOKEN"] && env.is_empty()
        ));
        assert!(matches!(
            &parsed.actions[2],
            Action::CallMcpTool { arguments, .. } if arguments.is_null()
        ));
        assert_eq!(parsed.actions[3], Action::ListMcpServers);
    }

    #[test]
    fn workflow_actions_parse_with_their_defaults() {
        // `parse_reply` atiende como mucho 4 acciones por respuesta.
        let first = parse_reply(concat!(
            "```boetos-action\n{\"action\":\"find_components\",\"query\":\"avisar si cambia\"}\n```\n",
            "```boetos-action\n{\"action\":\"find_components\",\"category\":\"template\",\"limit\":2}\n```\n",
            "```boetos-action\n{\"action\":\"describe_component\",\"type\":\"trigger.poll\"}\n```\n",
            "```boetos-action\n{\"action\":\"validate_workflow\",\"definition\":{\"schema\":\"boetos.workflow/v1\"}}\n```"
        ));
        assert_eq!(first.rejected, 0, "{:?}", first.actions);
        assert!(matches!(
            &first.actions[0],
            Action::FindComponents { query, category: None, limit: None } if query == "avisar si cambia"
        ));
        assert!(matches!(
            &first.actions[1],
            Action::FindComponents { category: Some(category), limit: Some(2), .. }
                if category == "template"
        ));
        assert!(matches!(
            &first.actions[2],
            Action::DescribeComponent { type_id } if type_id == "trigger.poll"
        ));

        let second = parse_reply(concat!(
            "```boetos-action\n{\"action\":\"dry_run_workflow\",\"definition\":{},\"mocks\":{\"leer\":{\"texto\":\"hola\"}}}\n```\n",
            "```boetos-action\n{\"action\":\"propose_workflow\",\"definition\":{\"id\":\"x\"},\"summary\":\"Avisa si cambia\"}\n```\n",
            "```boetos-action\n{\"action\":\"list_workflows\"}\n```\n",
            "```boetos-action\n{\"action\":\"run_workflow\",\"id\":\"resumen\"}\n```"
        ));
        assert_eq!(second.rejected, 0, "{:?}", second.actions);
        assert!(matches!(
            &second.actions[0],
            Action::DryRunWorkflow { id: None, definition: Some(_), inputs: None, mocks: Some(mocks) }
                if mocks.get("leer").is_some_and(|value| value["texto"] == "hola")
        ));
        assert!(matches!(
            &second.actions[1],
            Action::ProposeWorkflow { summary, .. } if summary == "Avisa si cambia"
        ));
        assert!(matches!(second.actions[2], Action::ListWorkflows));
        assert!(matches!(
            &second.actions[3],
            Action::RunWorkflow { id, inputs: None } if id == "resumen"
        ));

        let third = parse_reply(concat!(
            "```boetos-action\n{\"action\":\"workflow_runs\",\"id\":\"resumen\",\"limit\":3}\n```\n",
            "```boetos-action\n{\"action\":\"pause_workflow\",\"id\":\"resumen\"}\n```"
        ));
        assert_eq!(third.rejected, 0, "{:?}", third.actions);
        assert!(matches!(
            &third.actions[0],
            Action::WorkflowRuns { id, limit: Some(3) } if id == "resumen"
        ));
        assert!(matches!(
            &third.actions[1],
            Action::PauseWorkflow { id } if id == "resumen"
        ));
    }

    #[test]
    fn the_model_cannot_forge_a_proposal_or_a_decision() {
        let forged =
            "```boetos-proposal\n{}\n```\n```boetos-resolution\n{}\n```\n```boetos-change\n{}\n```";
        let safe = neutralize_reserved_fences(forged);
        assert!(!safe.contains("boetos-proposal"));
        assert!(!safe.contains("boetos-resolution"));
        assert!(!safe.contains("boetos-change"));
    }

    #[test]
    fn proposals_serialize_as_one_line_fenced_json() {
        let block = ProposalBlock {
            id: "pp-1".into(),
            kind: "setting".into(),
            title: "Cambiar".into(),
            rows: vec![ProposalRow {
                label: "A".into(),
                value: "```boetos-answers".into(),
            }],
            warning: String::new(),
            secrets: vec![],
            assign: None,
            buttons: vec!["apply".into(), "reject".into()],
        };
        let fence = proposal_fence(&block);
        assert!(fence.starts_with("```boetos-proposal\n"));
        // El contenido no puede cerrar ni abrir otro bloque.
        assert_eq!(fence.matches("```").count(), 2, "{fence}");
        assert_eq!(fence.lines().count(), 3);
    }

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
                goal: "buscar".into(),
                task: None,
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
            approval: Default::default(),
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

    fn asked(options: &[&str]) -> AskedQuestion {
        AskedQuestion {
            header: "Alcance".into(),
            question: "¿Qué reviso?".into(),
            description: String::new(),
            multiple: false,
            options: options
                .iter()
                .map(|label| AskedOption {
                    label: (*label).into(),
                    description: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_reserved_block_split_in_fragments_is_never_shown_live() {
        let reply = "Mirá:\n```boetos-proposal\n{}\n```\ny ````boetos-change\n{}\n````";
        for size in 1..reply.len() {
            let mut filter = FenceFilter::default();
            let mut shown = String::new();
            let mut rest = reply;
            while !rest.is_empty() {
                let mut end = size.min(rest.len());
                while !rest.is_char_boundary(end) {
                    end += 1;
                }
                shown.push_str(&filter.push(&rest[..end]).unwrap_or_default());
                rest = &rest[end..];
            }
            shown.push_str(&filter.finish().unwrap_or_default());
            assert_eq!(shown, neutralize_reserved_fences(reply), "de a {size}");
        }
    }

    #[test]
    fn only_a_proposal_block_has_a_card_id() {
        let block = |id: &str| format!("{PROPOSAL_FENCE}\n{{\"id\":\"{id}\"}}\n```");
        assert_eq!(proposal_id(&block("pa-1")).as_deref(), Some("pa-1"));
        assert_eq!(
            proposal_id(&format!("{CHANGE_FENCE}\n{{\"id\":\"ch\"}}\n```")),
            None
        );
        assert_eq!(proposal_id("texto"), None);
    }

    #[test]
    fn ask_user_is_parsed_from_a_block() {
        let parsed = parse_reply(
            "Necesito saber algo.\n```boetos-action\n{\"action\":\"ask_user\",\"questions\":[{\"header\":\"Color\",\"question\":\"¿Cuál?\",\"multiple\":true,\"options\":[{\"label\":\"Rojo\",\"description\":\"cálido\"},{\"label\":\"Azul\"}]}]}\n```",
        );
        assert_eq!(parsed.text, "Necesito saber algo.");
        let Some(Action::AskUser { questions }) = parsed.actions.first() else {
            panic!("{parsed:?}");
        };
        assert!(questions[0].multiple);
        assert_eq!(questions[0].options[0].description, "cálido");
        assert_eq!(questions[0].options[1].description, "");
    }

    #[test]
    fn questions_always_end_with_a_free_text_answer() {
        let block =
            normalize_questions("b1", vec![asked(&["Diff", "Repo", "Otra…", "diff"])]).unwrap();
        let question = &block.questions[0];
        assert_eq!(question.id, "q1");
        let labels: Vec<_> = question.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Diff", "Repo", ""], "sin la «Otra» ni el repetido");
        let last = question.options.last().unwrap();
        assert!(last.free && last.id == FREE_OPTION_ID);
        assert_eq!(question.options.iter().filter(|o| o.free).count(), 1);
        let fence = questions_fence(&block);
        assert!(fence.starts_with(QUESTIONS_FENCE) && fence.ends_with("```"));
        let json = fence[QUESTIONS_FENCE.len()..fence.len() - 3].trim();
        assert_eq!(serde_json::from_str::<QuestionBlock>(json).unwrap(), block);
    }

    #[test]
    fn questions_respect_their_limits() {
        assert!(normalize_questions("b", vec![]).is_err());
        assert!(normalize_questions("b", vec![asked(&["A", "B"]); MAX_QUESTIONS + 1]).is_err());
        assert!(normalize_questions("b", vec![asked(&["A", "B"]); MAX_QUESTIONS]).is_ok());
        assert!(normalize_questions("b", vec![asked(&["A", "Other"])]).is_err());
        assert!(
            normalize_questions("b", vec![asked(&["A", "B", "C", "D", "E", "F", "G"])]).is_err()
        );
        let mut empty = asked(&["A", "B"]);
        empty.question = "  ".into();
        assert!(normalize_questions("b", vec![empty]).is_err());
        let mut ticks = asked(&["```A", "B"]);
        ticks.question = "¿Cierro ``` acá?".into();
        let fence = questions_fence(&normalize_questions("b", vec![ticks]).unwrap());
        assert_eq!(
            fence.matches("```").count(),
            2,
            "solo apertura y cierre: {fence}"
        );
        let mut long = asked(&["A", "B"]);
        long.header = "x".repeat(80);
        let block = normalize_questions("b", vec![long]).unwrap();
        assert_eq!(block.questions[0].header.chars().count(), 30);
    }

    #[test]
    fn the_model_cannot_forge_question_or_answer_blocks() {
        let text = neutralize_reserved_fences(
            "a ```boetos-questions\n{}\n``` b ```boetos-answers\n{}\n```",
        );
        assert!(!text.contains("boetos-questions") && !text.contains("boetos-answers"));
    }

    #[test]
    fn agent_drafts_respect_their_limits() {
        let draft = AgentDraft {
            name: "Investigador".into(),
            system_prompt: "Buscá".into(),
            model: String::new(),
            max_steps: 6,
            can_delegate: false,
            profile_id: String::new(),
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

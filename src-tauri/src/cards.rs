//! Lo que dicen las tarjetas de aprobación y los avisos de cambio, en español e inglés.
//!
//! Son funciones puras: reciben los datos ya resueltos y `en` (`true` si la app está en inglés).
//! Los datos (comandos, direcciones, argumentos, textos del servidor o del agente) van tal cual;
//! solo se traduce lo que escribe Boetos. Lo que se le responde al modelo no sale de acá.

use crate::host_text::clip;

use boetos_tasks::{Action, McpSandbox, McpServerDefinition, ProposalRow};
use boetos_workflows::{Risk, WorkflowSummaryText};
use serde_json::Value;

use crate::settings_registry::Spec;

/// Da formato a la versión que corresponde. Las dos van juntas: no compila sin traducir.
macro_rules! say {
    ($en:expr; $spanish:literal, $english:literal $(, $arg:expr)* $(,)?) => {
        if $en { format!($english $(, $arg)*) } else { format!($spanish $(, $arg)*) }
    };
}

/// Contenido de una tarjeta, sin los botones ni lo que se ejecuta al aprobarla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    /// Tipo estable que lee el panel (`setting`, `mcp_add`…); no se traduce.
    pub kind: &'static str,
    pub title: String,
    pub rows: Vec<ProposalRow>,
    /// Aviso de riesgo; vacío si no hay.
    pub warning: String,
}

pub(crate) fn row(label: impl Into<String>, value: impl Into<String>) -> ProposalRow {
    ProposalRow {
        label: label.into(),
        value: value.into(),
    }
}

/// Filas que comparten varias tarjetas.
fn server_row(en: bool, name: &str) -> ProposalRow {
    row(say!(en; "Servidor", "Server"), name)
}

fn description_row(en: bool, text: &str) -> ProposalRow {
    row(
        say!(en; "Descripción", "Description"),
        clip(text.trim(), 300),
    )
}

fn permissions_row(en: bool, text: impl Into<String>) -> ProposalRow {
    row(say!(en; "Permisos", "Permissions"), text)
}

fn yes_no(en: bool, on: bool) -> String {
    if on {
        say!(en; "sí", "yes")
    } else {
        say!(en; "no", "no")
    }
}

/// Qué es un ajuste, para la persona.
pub(crate) fn setting_name(en: bool, spec: &Spec) -> &'static str {
    if en { spec.english } else { spec.description }
}

/// Valor de un ajuste, para la persona.
pub(crate) fn setting_value(en: bool, value: &Value) -> String {
    match value {
        Value::Bool(on) => yes_no(en, *on),
        Value::String(text) if text.is_empty() => say!(en; "(vacío)", "(empty)"),
        Value::String(text) => text.clone(),
        Value::Null => say!(en; "(sin definir)", "(not set)"),
        other => other.to_string(),
    }
}

/// Cambiar un ajuste. `destination` es el dominio nuevo si cambia la dirección del proveedor.
pub(crate) fn setting(
    en: bool,
    spec: &Spec,
    before: &Value,
    after: &Value,
    destination: Option<&str>,
) -> Card {
    let mut rows = vec![
        row(say!(en; "Ajuste", "Setting"), setting_name(en, spec)),
        row(say!(en; "Antes", "Before"), setting_value(en, before)),
        row(say!(en; "Después", "After"), setting_value(en, after)),
    ];
    let warning = match spec.id {
        "chat.base_url" => {
            rows.push(row(
                say!(en; "Destino", "Destination"),
                destination.unwrap_or_default(),
            ));
            say!(en;
                "Tus conversaciones se enviarán a este destino. La clave guardada no: si el nuevo pide una, la escribís vos en Ajustes › Proveedor.",
                "Your conversations will be sent to this destination. The saved key will not: if the new one needs a key, you type it in Settings › Provider.")
        }
        "chat.model" | "chat.kind" => say!(en;
            "Cambia el modelo o la familia de API con la que conversa Boetos.",
            "Changes the model or the API family Boetos talks to."),
        _ => String::new(),
    };
    Card {
        kind: "setting",
        title: say!(en; "Cambiar «{}»", "Change “{}”", spec.id),
        rows,
        warning,
    }
}

/// Usar una skill publicada por un servidor. `files` son sus rutas relativas.
pub(crate) fn mcp_skill(
    en: bool,
    server: &str,
    skill: &str,
    description: &str,
    size: u64,
    files: &[&str],
) -> Card {
    let mut rows = vec![
        server_row(en, server),
        row("Skill", skill),
        description_row(en, description),
        row(
            say!(en; "Archivos", "Files"),
            format!("{} ({size} bytes)", files.len()),
        ),
    ];
    rows.extend(
        files
            .iter()
            .map(|file| row(say!(en; "Archivo", "File"), *file)),
    );
    Card {
        kind: "mcp_skill",
        title: say!(en; "Usar la skill «{}» de «{}»", "Use the skill “{}” from “{}”", skill, server),
        rows,
        warning: say!(en;
            "Son instrucciones escritas por el servidor, no por vos ni por Boetos. No dan permisos nuevos, pero pueden influir en lo que el agente haga o proponga. Si el servidor la cambia, se vuelve a pedir.",
            "These instructions were written by the server, not by you or Boetos. They grant no new permissions, but they can influence what the agent does or proposes. If the server changes them, you will be asked again."),
    }
}

/// Qué puede tocar un servidor local.
fn isolation_rows(en: bool, sandbox: Option<&McpSandbox>) -> Vec<ProposalRow> {
    let label = say!(en; "Aislamiento", "Isolation");
    let Some(sandbox) = sandbox else {
        return vec![row(
            label,
            say!(en; "No: ve todo lo que ves vos", "None: it can see everything you can"),
        )];
    };
    let mut rows = vec![
        row(label, say!(en; "Sí", "Yes")),
        row(
            "Internet",
            if sandbox.network {
                say!(en; "Permitida", "Allowed")
            } else {
                say!(en; "Bloqueada", "Blocked")
            },
        ),
    ];
    rows.extend(sandbox.folders.iter().map(|folder| {
        let label = if folder.write {
            say!(en; "Puede modificar", "Can change")
        } else {
            say!(en; "Puede leer", "Can read")
        };
        row(label, folder.path.clone())
    }));
    rows
}

/// Agregar un servidor MCP. `domain` es el de la dirección si es remoto; `asked` y `runs` son la
/// línea de comando que pidió el agente y la que se va a ejecutar si es local.
pub(crate) fn mcp_add(
    en: bool,
    name: &str,
    definition: &McpServerDefinition,
    domain: &str,
    asked: &str,
    runs: &str,
    why: &str,
) -> Card {
    let mut rows = vec![row(say!(en; "Nombre", "Name"), name)];
    let kind = say!(en; "Tipo", "Type");
    let warning = if let Some(url) = &definition.url {
        rows.push(row(kind, say!(en; "Remoto (HTTP)", "Remote (HTTP)")));
        rows.push(row(say!(en; "Dirección", "Address"), url.clone()));
        rows.push(row(say!(en; "Dominio", "Domain"), domain));
        if definition.oauth_scopes.is_empty() {
            say!(en;
                "Los argumentos de cada llamada y el token se enviarán a {}.",
                "The arguments of every call and the token will be sent to {}.", domain)
        } else {
            rows.push(row(
                say!(en; "Inicio de sesión", "Sign-in"),
                say!(en; "En tu navegador, apenas apruebes", "In your browser, as soon as you approve"),
            ));
            rows.push(permissions_row(en, definition.oauth_scopes.join(" ")));
            say!(en;
                "Los argumentos de cada llamada y la sesión se enviarán a {}. Antes de iniciar sesión, fijate que la página que se abre sea del servicio que esperás.",
                "The arguments of every call and the session will be sent to {}. Before signing in, check that the page that opens belongs to the service you expect.", domain)
        }
    } else {
        rows.push(row(
            kind,
            say!(en; "Local (proceso en tu equipo)", "Local (process on your computer)"),
        ));
        rows.push(row(say!(en; "Comando pedido", "Requested command"), asked));
        rows.push(row(say!(en; "Se ejecutará", "Will run"), runs));
        rows.extend(isolation_rows(en, definition.sandbox.as_ref()));
        if definition.sandbox.is_some() {
            say!(en;
            "Va a ejecutar este programa aislado: no ve el resto de tus archivos. Con internet, puede enviar afuera lo que lea.",
            "It will run this program isolated: it cannot see the rest of your files. With internet, it can send out whatever it reads.")
        } else {
            say!(en;
            "Va a ejecutar este programa con tus permisos, igual que si lo abrieras vos. Aprobalo solo si reconocés el comando.",
            "It will run this program with your permissions, just as if you had opened it. Approve it only if you recognize the command.")
        }
    };
    for (key, value) in &definition.env {
        rows.push(row(
            say!(en; "Variable", "Variable"),
            format!("{key}={value}"),
        ));
    }
    if !why.trim().is_empty() {
        rows.push(row(say!(en; "Para qué", "Purpose"), why.trim()));
    }
    Card {
        kind: "mcp_add",
        title: say!(en; "Agregar el servidor MCP «{}»", "Add the MCP server “{}”", name),
        rows,
        warning,
    }
}

/// Quitar un servidor MCP; `domain` si es remoto.
pub(crate) fn mcp_remove(en: bool, name: &str, domain: Option<&str>) -> Card {
    let kind = match domain {
        None => "Local".to_owned(),
        Some(domain) => say!(en; "Remoto ({})", "Remote ({})", domain),
    };
    Card {
        kind: "mcp_remove",
        title: say!(en; "Quitar el servidor MCP «{}»", "Remove the MCP server “{}”", name),
        rows: vec![server_row(en, name), row(say!(en; "Tipo", "Type"), kind)],
        warning: say!(en;
            "Se quitan también sus herramientas, sus asignaciones y sus permisos «siempre».",
            "Its tools, assignments and “always” permissions are removed too."),
    }
}

/// Iniciar sesión en un servidor MCP remoto.
pub(crate) fn mcp_sign_in(en: bool, name: &str, domain: &str, scopes: &[String]) -> Card {
    Card {
        kind: "mcp_add",
        title: say!(en; "Iniciar sesión en «{}»", "Sign in to “{}”", name),
        rows: vec![
            server_row(en, domain),
            permissions_row(en, scopes.join(" ")),
        ],
        warning: say!(en;
            "Se abre tu navegador. Fijate que la página sea del servicio que esperás.",
            "Your browser will open. Check that the page belongs to the service you expect."),
    }
}

/// Habilitar o deshabilitar una herramienta MCP.
pub(crate) fn mcp_tool(
    en: bool,
    server: &str,
    tool: &str,
    description: &str,
    enabled: bool,
) -> Card {
    Card {
        kind: "mcp_tool",
        title: if enabled {
            say!(en; "Habilitar la herramienta «{}»", "Enable the tool “{}”", tool)
        } else {
            say!(en; "Deshabilitar la herramienta «{}»", "Disable the tool “{}”", tool)
        },
        rows: vec![
            server_row(en, server),
            row(say!(en; "Herramienta", "Tool"), tool),
            description_row(en, description),
        ],
        warning: String::new(),
    }
}

/// El aviso de una llamada que envía o invita a terceros, delante del que ya tenía.
pub(crate) fn sends_warning(en: bool, rest: &str) -> String {
    let sends = say!(en;
        "Envía o invita a otras personas: revisá destinatarios, asunto y texto.",
        "It sends to or invites other people: check recipients, subject and text.");
    format!("{sends} {rest}")
}

/// Llamar a una herramienta MCP con `arguments` (JSON ya legible); `domain` si es remota y
/// `isolated` si es de un servidor local aislado.
pub(crate) fn mcp_call(
    en: bool,
    server: &str,
    tool: &str,
    description: &str,
    arguments: &str,
    domain: Option<&str>,
    isolated: bool,
) -> Card {
    let mut rows = vec![
        server_row(en, server),
        row(say!(en; "Herramienta", "Tool"), tool),
        description_row(en, description),
        row(say!(en; "Argumentos", "Arguments"), arguments),
    ];
    let warning = match domain {
        Some(domain) => {
            rows.push(row(say!(en; "Dominio", "Domain"), domain));
            say!(en; "Los argumentos se envían a {}.", "The arguments are sent to {}.", domain)
        }
        None if isolated => say!(en;
            "El servidor corre aislado: solo puede usar su carpeta y las que le permitiste.",
            "The server runs isolated: it can only use its own folder and the ones you allowed."),
        None => say!(en;
            "El servidor corre con tus permisos y puede leer o cambiar tus archivos.",
            "The server runs with your permissions and can read or change your files."),
    };
    Card {
        kind: "mcp_call",
        title: say!(en; "Usar «{}» de {}", "Use “{}” from {}", tool, server),
        rows,
        warning,
    }
}

/// Lo que la tarjeta de un workflow necesita además de su resumen.
pub(crate) struct WorkflowCard<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Lo que el agente dice que hace.
    pub summary: &'a str,
    /// Resumen generado desde la definición, ya en el idioma de `en`.
    pub text: &'a WorkflowSummaryText,
    pub risk: Risk,
    /// Pide más permisos que una versión ya guardada.
    pub widens: bool,
    /// Herramientas MCP que se le permiten al aprobarlo.
    pub tools: &'a [String],
    /// Versión que sigue corriendo mientras se decide.
    pub running: Option<u32>,
}

fn risk_name(en: bool, risk: Risk) -> String {
    match risk {
        Risk::Read => say!(en; "solo lee", "read only"),
        Risk::Notify => say!(en; "solo avisa", "only notifies"),
        Risk::LocalWrite => say!(en; "escribe en el equipo", "writes on this computer"),
        Risk::External => say!(en; "envía datos fuera", "sends data out"),
        Risk::Destructive => say!(en; "puede borrar", "can delete"),
    }
}

/// Aprobar un workflow propuesto. La etiqueta «Id» no se traduce: el panel la usa para abrirlo.
pub(crate) fn workflow(en: bool, card: &WorkflowCard<'_>) -> Card {
    let joined = |items: &[String]| {
        if items.is_empty() {
            say!(en; "nada", "nothing")
        } else {
            items.join("; ")
        }
    };
    let text = card.text;
    let mut rows = vec![
        row("Id", card.id),
        row(
            say!(en; "Resumen", "Summary"),
            clip(card.summary.trim(), 300),
        ),
        row(say!(en; "Se dispara", "Triggers"), joined(&text.triggers)),
        row(say!(en; "Lee", "Reads"), joined(&text.reads)),
        row(
            say!(en; "Escribe o avisa", "Writes or notifies"),
            joined(&text.writes),
        ),
        row(say!(en; "Envía a", "Sends to"), joined(&text.sends)),
        row(
            say!(en; "Riesgo", "Risk"),
            say!(en; "máximo: {}", "highest: {}", risk_name(en, card.risk)),
        ),
        row(say!(en; "Costo", "Cost"), text.cost.clone()),
        permissions_row(en, joined(&text.permissions)),
    ];
    if !card.tools.is_empty() {
        rows.push(row(
            say!(en; "Va a poder usar", "Will be able to use"),
            say!(en; "{} (solo este workflow)", "{} (this workflow only)", card.tools.join(", ")),
        ));
    }
    if let Some(version) = card.running {
        rows.push(row(
            say!(en; "Mientras tanto", "Meanwhile"),
            say!(en;
                "Sigue como está (versión {}) hasta que lo apruebes",
                "It stays as it is (version {}) until you approve", version),
        ));
    }
    let warning = if card.widens {
        say!(en;
            "Pide más permisos que la versión guardada.",
            "It asks for more permissions than the saved version.")
    } else {
        match card.risk {
            Risk::External => say!(en;
                "Enviará datos fuera del equipo (red o proveedor del modelo): revisá qué sale y adónde.",
                "It will send data out of this computer (network or model provider): check what leaves and where it goes."),
            Risk::Destructive => say!(en;
                "Puede borrar o causar cambios que no se pueden deshacer.",
                "It can delete or cause changes that cannot be undone."),
            Risk::LocalWrite => say!(en;
                "Escribirá en el equipo (archivos o su estado): revisá dónde.",
                "It will write on this computer (files or its own state): check where."),
            Risk::Read | Risk::Notify => String::new(),
        }
    };
    Card {
        kind: "workflow",
        title: say!(en; "Workflow «{}»", "Workflow “{}”", card.name),
        rows,
        warning,
    }
}

/// Todos los datos de una acción, completos: es exactamente lo que se va a ejecutar.
pub(crate) fn action_rows(en: bool, action: &Action) -> Vec<ProposalRow> {
    let Ok(Value::Object(fields)) = serde_json::to_value(action) else {
        return Vec::new();
    };
    fields
        .into_iter()
        .filter(|(key, _)| key != "action")
        .filter_map(|(key, value)| {
            let text = match value {
                Value::Null => return None,
                Value::Array(items) if items.is_empty() => return None,
                Value::String(text) if text.is_empty() => return None,
                Value::String(text) => text,
                Value::Bool(on) => yes_no(en, on),
                other => serde_json::to_string_pretty(&other).unwrap_or_default(),
            };
            let label = match key.as_str() {
                "agent" => say!(en; "Agente", "Agent"),
                "contact" => say!(en; "Para", "To"),
                "options" => say!(en; "Horarios propuestos", "Proposed times"),
                "goal" => say!(en; "Encargo", "Task"),
                "title" => say!(en; "Título", "Title"),
                "content" | "text" => say!(en; "Texto", "Text"),
                "body" | "message" => say!(en; "Mensaje", "Message"),
                "speak" => say!(en; "En voz alta", "Out loud"),
                "name" => say!(en; "Nombre", "Name"),
                "instructions" | "system_prompt" => say!(en; "Instrucciones", "Instructions"),
                "prompt" => say!(en; "Pedido", "Request"),
                "cron" => say!(en; "Horario", "Schedule"),
                "at" => say!(en; "Cuándo", "When"),
                "event" => say!(en; "Evento", "Event"),
                "category" => say!(en; "Categoría", "Category"),
                "keep_days" => say!(en; "Días que se guarda", "Days kept"),
                "related" => say!(en; "Relacionado con", "Related to"),
                "relation" => say!(en; "Relación", "Relation"),
                "from" => say!(en; "Desde", "From"),
                "to" => say!(en; "Hacia", "To"),
                "model" => say!(en; "Modelo", "Model"),
                "query" => say!(en; "Búsqueda", "Search"),
                "project" => say!(en; "Proyecto", "Project"),
                "path" => say!(en; "Archivo", "File"),
                "command" => say!(en; "Comando", "Command"),
                "old" => say!(en; "Antes", "Before"),
                "new" => say!(en; "Después", "After"),
                "from_line" => say!(en; "Desde la línea", "From line"),
                "timeout_secs" => say!(en; "Tope en segundos", "Time limit (seconds)"),
                "inputs" => say!(en; "Entradas", "Inputs"),
                "limit" => say!(en; "Máximo", "Maximum"),
                "server" => say!(en; "Servidor", "Server"),
                "tool" => say!(en; "Herramienta", "Tool"),
                "ids" => say!(en; "Ajustes", "Settings"),
                "id" => "Id".to_owned(),
                _ => key,
            };
            Some(row(label, text))
        })
        .collect()
}

/// Qué hace una acción, en una línea: título de su tarjeta y nota en el chat.
pub(crate) fn action_label(en: bool, action: &Action) -> String {
    match action {
        Action::Delegate { agent, goal, .. } => {
            say!(en; "Delegar a {}: {}", "Delegate to {}: {}", agent, clip(goal, 60))
        }
        Action::LoadActions { group } => {
            say!(en; "Cargar acciones ({})", "Load actions ({})", clip(group, 20))
        }
        Action::ListAgents => say!(en; "Listar agentes", "List agents"),
        Action::LookAtProgram { program } => {
            say!(en; "Mirar la ventana de {}", "Look at the window of {}", clip(program, 40))
        }
        Action::ClickElement { .. } => say!(en; "Hacer clic en un programa", "Click in a program"),
        Action::TypeText { text, .. } => {
            say!(en; "Escribir en un programa: {}", "Type in a program: {}", clip(text, 60))
        }
        Action::MessageContact { contact, .. } => {
            say!(en; "Mandar un mensaje a {}", "Send a message to {}", clip(contact, 40))
        }
        Action::OpenPage { url } => {
            say!(en; "Abrir {}", "Open {}", clip(url, 60))
        }
        Action::LookAtPage => say!(en; "Mirar la página", "Look at the page"),
        Action::ClickPage { .. } => say!(en; "Hacer clic en la página", "Click on the page"),
        Action::TypeInPage { text, .. } => {
            say!(en; "Escribir en la página: {}", "Type on the page: {}", clip(text, 60))
        }
        Action::LoginPage => {
            say!(en; "Iniciar sesión con la clave guardada", "Log in with the saved password")
        }
        Action::SaveLogin => say!(en; "Guardar una clave", "Save a password"),
        Action::ListRuns => say!(en; "Listar ejecuciones", "List runs"),
        Action::RunStatus { .. } => say!(en; "Consultar una ejecución", "Check a run"),
        Action::WaitRun { .. } => say!(en; "Esperar una ejecución", "Wait for a run"),
        Action::CancelRun { .. } => say!(en; "Cancelar una ejecución", "Cancel a run"),
        Action::CreateAgent {
            name,
            temporary: true,
            ..
        } => {
            say!(en; "Crear agente temporal {}", "Create temporary agent {}", name)
        }
        Action::CreateAgent { name, .. } => {
            say!(en; "Crear agente {}", "Create agent {}", name)
        }
        Action::Schedule { name, cron, .. } => {
            say!(en; "Programar «{}» ({})", "Schedule “{}” ({})", name, cron)
        }
        Action::Hook { name, event, .. } => {
            say!(en; "Crear hook «{}» ({})", "Create hook “{}” ({})", name, event)
        }
        Action::ListProjects => say!(en; "Listar proyectos", "List projects"),
        Action::ListFiles { path } if path.is_empty() => {
            say!(en; "Listar el proyecto", "List the project")
        }
        Action::ListFiles { path } => say!(en; "Listar {path}", "List {path}"),
        Action::SearchFiles { query, .. } => {
            say!(en; "Buscar «{query}» en el proyecto", "Search the project for “{query}”")
        }
        Action::ReadFile { path, .. } => say!(en; "Leer {path}", "Read {path}"),
        Action::ReadPage { .. } => say!(en; "Leer página web", "Read web page"),
        Action::WebSearch { .. } => say!(en; "Buscar en SearXNG", "Search with SearXNG"),
        Action::SearchChats { .. } => say!(en; "Buscar en chats", "Search chats"),
        Action::WriteFile { path, .. } => say!(en; "Escribir {path}", "Write {path}"),
        Action::EditFile { path, .. } => say!(en; "Editar {path}", "Edit {path}"),
        Action::RunCommand { command, .. } => {
            say!(en; "Ejecutar: {command}", "Run: {command}")
        }
        Action::ProjectStatus { project } => {
            say!(en; "Estado del proyecto {}", "Status of project {}", project)
        }
        Action::SaveSkill { name, .. } => say!(en; "Guardar skill {}", "Save skill {}", name),
        Action::Remember { title, .. } => {
            say!(en; "Recordar: {}", "Remember: {}", clip(title, 60))
        }
        Action::Recall { query, .. } => match query {
            Some(q) if !q.trim().is_empty() => {
                say!(en; "Buscar en la memoria: {}", "Search memory: {}", clip(q, 60))
            }
            _ => say!(en; "Buscar en la memoria", "Search memory"),
        },
        Action::Forget { .. } => say!(en; "Olvidar un recuerdo", "Forget a memory"),
        Action::Notify { title, .. } => say!(en; "Avisar: {}", "Notify: {}", clip(title, 60)),
        Action::Remind { text, .. } => {
            say!(en; "Recordar más tarde: {}", "Remind later: {}", clip(text, 60))
        }
        Action::ListReminders => say!(en; "Listar recordatorios", "List reminders"),
        Action::CancelReminder { .. } => {
            say!(en; "Cancelar un recordatorio", "Cancel a reminder")
        }
        Action::NewChat { title, .. } => {
            say!(en; "Abrir chat: {}", "Open chat: {}", clip(title, 60))
        }
        Action::Speak { .. } => say!(en; "Decir en voz alta", "Say out loud"),
        Action::GetSettings { .. } => say!(en; "Leer los ajustes", "Read the settings"),
        Action::ChangeSetting { id, .. } => {
            say!(en; "Cambiar el ajuste {}", "Change the setting {}", clip(id, 40))
        }
        Action::OpenSettings { tab } => {
            say!(en; "Abrir Ajustes ({})", "Open Settings ({})", clip(tab, 20))
        }
        Action::ListMcpServers => say!(en; "Listar servidores MCP", "List MCP servers"),
        Action::AddMcpServer { name, .. } => {
            say!(en; "Agregar el servidor MCP {}", "Add the MCP server {}", clip(name, 60))
        }
        Action::RemoveMcpServer { .. } => {
            say!(en; "Quitar un servidor MCP", "Remove an MCP server")
        }
        Action::SignInMcpServer { .. } => {
            say!(en; "Iniciar sesión en un servidor MCP", "Sign in to an MCP server")
        }
        Action::ListMcpSkills { .. } => {
            say!(en; "Listar skills de servidores MCP", "List skills from MCP servers")
        }
        Action::LoadMcpSkill { uri, .. } => {
            say!(en; "Cargar la skill {}", "Load the skill {}", clip(uri, 80))
        }
        Action::SetMcpTool { tool, .. } => {
            say!(en; "Cambiar la herramienta {}", "Change the tool {}", clip(tool, 60))
        }
        Action::ListMcpTools {
            tool: Some(tool), ..
        } => say!(en; "Ver la herramienta MCP {}", "View the MCP tool {}", clip(tool, 60)),
        Action::ListMcpTools { .. } => say!(en; "Listar herramientas MCP", "List MCP tools"),
        Action::CallMcpTool { server, tool, .. } => {
            format!("MCP: {}/{}", clip(server, 40), clip(tool, 60))
        }
        Action::FindComponents { query, .. } if query.trim().is_empty() => {
            say!(en; "Buscar componentes de workflow", "Find workflow components")
        }
        Action::FindComponents { query, .. } => {
            say!(en; "Buscar componente: {}", "Find component: {}", clip(query, 60))
        }
        Action::DescribeComponent { type_id } => {
            say!(en; "Ver el componente {}", "View the component {}", clip(type_id, 60))
        }
        Action::ValidateWorkflow { .. } => say!(en; "Validar un workflow", "Validate a workflow"),
        Action::DryRunWorkflow { id: Some(id), .. } => {
            say!(en; "Ensayar el workflow {}", "Rehearse the workflow {}", clip(id, 60))
        }
        Action::DryRunWorkflow { .. } => {
            say!(en; "Ensayar un workflow (en seco)", "Rehearse a workflow (dry run)")
        }
        Action::ProposeWorkflow { definition, .. } => {
            match definition.get("name").and_then(Value::as_str) {
                Some(name) => {
                    say!(en; "Preparar el workflow {}", "Prepare the workflow {}", clip(name, 60))
                }
                None => say!(en; "Preparar el workflow sin nombre", "Prepare an unnamed workflow"),
            }
        }
        Action::ListWorkflows => say!(en; "Listar workflows", "List workflows"),
        Action::RunWorkflow { id, .. } => {
            say!(en; "Ejecutar el workflow {}", "Run the workflow {}", clip(id, 60))
        }
        Action::WorkflowRuns { id, .. } => {
            say!(en; "Historial del workflow {}", "History of the workflow {}", clip(id, 60))
        }
        Action::PauseWorkflow { id } => {
            say!(en; "Pausar el workflow {}", "Pause the workflow {}", clip(id, 60))
        }
        Action::LinkMemories { .. } => say!(en; "Relacionar recuerdos", "Link memories"),
        Action::MemorySource { .. } => {
            say!(en; "Ver el origen de un recuerdo", "View where a memory came from")
        }
        Action::RequestScreen { .. } => say!(en; "Pedir ver la pantalla", "Ask to see your screen"),
        Action::AskUser { questions } => match questions.len() {
            1 => say!(en; "Preguntar a la persona", "Ask you a question"),
            n => say!(en; "Hacer {} preguntas a la persona", "Ask you {} questions", n),
        },
    }
}

/// Quién pide la acción, cuando no es el agente del chat.
pub(crate) fn asker_row(en: bool, agent: &str) -> ProposalRow {
    row(say!(en; "Lo pide", "Requested by"), agent)
}

/// Qué se va a poder deshacer de un comando; `uncovered` son los archivos que no se copian.
pub(crate) fn undo_row(en: bool, uncovered: usize) -> ProposalRow {
    let mut value = say!(
        en;
        "solo los archivos de la carpeta; no la red, bases de datos ni carpetas generadas",
        "only files in the folder; not network, databases or generated folders"
    )
    .to_owned();
    if uncovered > 0 {
        value.push_str(&say!(
            en;
            ". Sin copia: {} archivo(s) demasiado grandes",
            ". No copy: {} file(s), too large",
            uncovered
        ));
    }
    row(say!(en; "Se puede deshacer", "Can be undone"), &value)
}

/// Si escribir crea el archivo o reemplaza uno, y cuántas líneas tenía ese.
pub(crate) fn write_row(en: bool, replaced: Option<usize>) -> ProposalRow {
    let value = match replaced {
        None => say!(en; "crea un archivo nuevo", "creates a new file").to_owned(),
        Some(lines) => {
            say!(en; "reemplaza un archivo de {} líneas", "replaces a file of {} lines", lines)
        }
    };
    row(say!(en; "Qué hace", "What it does"), &value)
}

/// Hasta dónde llega «siempre» en esta tarjeta.
pub(crate) fn always_row(en: bool, scope: &str) -> ProposalRow {
    row(
        say!(en; "«Siempre» vale para", "“Always” applies to"),
        scope,
    )
}

/// Mensaje que acompaña a la tarjeta que un agente deja en un chat.
pub(crate) fn needs_permission(en: bool, agent: &str) -> String {
    say!(en; "**{}** necesita tu permiso.", "**{}** needs your permission.", agent)
}

/// Permisos «siempre», como se ven en la tarjeta y en Ajustes.
pub(crate) fn grant_delegate(en: bool, agent: &str) -> String {
    say!(en; "Delegar en {}", "Delegate to {}", agent)
}
pub(crate) fn grant_run_workflow(en: bool, name: &str) -> String {
    say!(en; "Ejecutar el workflow «{}»", "Run the workflow “{}”", name)
}
pub(crate) fn grant_pause_workflow(en: bool, id: &str) -> String {
    say!(en; "Pausar el workflow {}", "Pause the workflow {}", id)
}
pub(crate) fn grant_setting(en: bool, spec: Option<&Spec>, id: &str) -> String {
    let what = spec.map_or(id, |spec| setting_name(en, spec));
    say!(en; "Cambiar el ajuste «{}»", "Change the setting “{}”", what)
}
/// `None` si la acción no admite «siempre».
pub(crate) fn grant_action(en: bool, name: &str) -> Option<String> {
    Some(match name {
        "remember" => say!(en; "Guardar recuerdos", "Save memories"),
        "link_memories" => say!(en; "Relacionar recuerdos", "Link memories"),
        "forget" => say!(en; "Olvidar recuerdos", "Forget memories"),
        "notify" => say!(en; "Mostrar avisos", "Show notifications"),
        "remind" => say!(en; "Programar recordatorios", "Set reminders"),
        "cancel_reminder" => say!(en; "Cancelar recordatorios", "Cancel reminders"),
        "new_chat" => say!(en; "Abrir chats", "Open chats"),
        "speak" => say!(en; "Hablar en voz alta", "Speak out loud"),
        "cancel_run" => say!(en; "Cancelar ejecuciones", "Cancel runs"),
        "create_agent" => say!(en; "Crear agentes", "Create agents"),
        "schedule" => say!(en; "Programar tareas", "Schedule tasks"),
        "hook" => say!(en; "Reaccionar a eventos", "React to events"),
        "save_skill" => say!(en; "Guardar skills", "Save skills"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_registry::{SPECS, spec};
    use boetos_tasks::SandboxFolder;
    use serde_json::json;

    /// Una tarjeta de cada tipo, con datos sin palabras en español.
    fn all(en: bool) -> Vec<Card> {
        let remote = McpServerDefinition {
            url: Some("https://a.test/mcp".into()),
            ..Default::default()
        };
        let oauth = McpServerDefinition {
            oauth_scopes: vec!["mail.read".into()],
            ..remote.clone()
        };
        let local = McpServerDefinition {
            command: "C:/x.exe".into(),
            env: vec![("K".into(), "V".into())],
            ..Default::default()
        };
        let folder = |path: &str, write| SandboxFolder {
            path: path.into(),
            write,
        };
        let isolated = McpServerDefinition {
            sandbox: Some(McpSandbox {
                network: false,
                folders: vec![folder("C:/in", false), folder("C:/out", true)],
            }),
            ..local.clone()
        };
        let mut cards = vec![
            mcp_skill(en, "srv", "sk", "d", 10, &["SKILL.md", "a.md"]),
            mcp_add(en, "srv", &remote, "a.test", "", "", ""),
            mcp_add(en, "srv", &oauth, "a.test", "", "", ""),
            mcp_add(en, "srv", &local, "", "x", "C:/x.exe", "test"),
            mcp_add(en, "srv", &isolated, "", "x", "C:/x.exe", "test"),
            mcp_remove(en, "srv", None),
            mcp_remove(en, "srv", Some("a.test")),
            mcp_sign_in(en, "srv", "a.test", &["mail.read".into()]),
            mcp_tool(en, "srv", "t", "d", true),
            mcp_tool(en, "srv", "t", "d", false),
            mcp_call(en, "srv", "t", "d", "{}", None, false),
            mcp_call(en, "srv", "t", "d", "{}", None, true),
            mcp_call(en, "srv", "t", "d", "{}", Some("a.test"), false),
        ];
        for spec in SPECS {
            cards.push(setting(
                en,
                spec,
                &Value::Null,
                &json!(true),
                Some("a.test"),
            ));
            cards.push(setting(en, spec, &json!(""), &json!(false), None));
        }
        let mut def = boetos_workflows::templates().remove(0);
        def.permissions.fs.read = vec!["C:/in".into()];
        let text = boetos_workflows::summarize(&def, &boetos_workflows::Catalog::builtin(), en);
        for risk in [
            Risk::Read,
            Risk::Notify,
            Risk::LocalWrite,
            Risk::External,
            Risk::Destructive,
        ] {
            cards.push(workflow(
                en,
                &WorkflowCard {
                    id: "w",
                    name: "W",
                    summary: "s",
                    text: &text,
                    risk,
                    widens: risk == Risk::Read,
                    tools: &["srv: t".into()],
                    running: Some(2),
                },
            ));
        }
        cards
    }

    #[test]
    fn a_local_server_card_says_what_it_can_touch() {
        let mut server = McpServerDefinition {
            command: "C:/x.exe".into(),
            ..Default::default()
        };
        let card = mcp_add(false, "srv", &server, "", "x", "x", "");
        assert!(card.warning.contains("con tus permisos"));
        assert!(card.rows.iter().any(|r| r.value.starts_with("No: ve todo")));
        server.sandbox = Some(McpSandbox {
            network: true,
            folders: vec![SandboxFolder {
                path: "C:/notas".into(),
                write: true,
            }],
        });
        let card = mcp_add(false, "srv", &server, "", "x", "x", "");
        assert!(!card.warning.contains("con tus permisos"));
        for (label, value) in [
            ("Aislamiento", "Sí"),
            ("Internet", "Permitida"),
            ("Puede modificar", "C:/notas"),
        ] {
            assert!(
                card.rows
                    .iter()
                    .any(|r| r.label == label && r.value == value),
                "{label}"
            );
        }
    }

    /// Letras y palabras que solo aparecen en la versión en español.
    fn looks_spanish(text: &str) -> bool {
        text.contains(|c: char| "áéíóúñ¿¡«»".contains(c))
            || text
                .to_lowercase()
                .split(|c: char| !c.is_alphabetic())
                .any(|word| {
                    [
                        "el",
                        "la",
                        "los",
                        "las",
                        "de",
                        "que",
                        "con",
                        "una",
                        "para",
                        "se",
                        "tus",
                        "servidor",
                        "herramienta",
                        "permisos",
                        "ajuste",
                        "nombre",
                        "archivo",
                    ]
                    .contains(&word)
                })
    }

    #[test]
    fn every_card_is_written_in_the_chosen_language() {
        let (spanish, english) = (all(false), all(true));
        assert_eq!(spanish.len(), english.len());
        for (es, en) in spanish.iter().zip(&english) {
            assert_eq!(es.kind, en.kind);
            assert_eq!(es.rows.len(), en.rows.len(), "faltan filas en {}", en.title);
            assert_eq!(es.warning.is_empty(), en.warning.is_empty(), "{}", en.title);
            let whole = std::iter::once(en.title.clone())
                .chain(
                    en.rows
                        .iter()
                        .flat_map(|r| [r.label.clone(), r.value.clone()]),
                )
                .chain([en.warning.clone()]);
            for text in whole {
                assert!(!looks_spanish(&text), "sin traducir: {text}");
            }
            assert!(
                es.rows
                    .iter()
                    .any(|r| looks_spanish(&r.label) || looks_spanish(&r.value))
                    || looks_spanish(&es.title),
                "{es:?}"
            );
        }
    }

    #[test]
    fn the_card_shows_what_will_happen_in_both_languages() {
        let url = spec("chat.base_url").unwrap();
        for en in [false, true] {
            let card = setting(
                en,
                url,
                &json!(""),
                &json!("https://b.test"),
                Some("b.test"),
            );
            assert!(card.rows.iter().any(|r| r.value == "b.test"), "{card:?}");
            assert!(card.warning.contains(if en {
                "saved key will not"
            } else {
                "clave guardada no"
            }));
            let call = mcp_call(en, "srv", "t", "", "{\"a\": 1}", Some("a.test"), false);
            assert!(call.rows.iter().any(|r| r.value == "{\"a\": 1}"));
            assert!(call.warning.contains("a.test"));
        }
        // El panel abre el editor con esta etiqueta: no cambia con el idioma.
        let id = |cards: Vec<Card>| cards.last().unwrap().rows[0].clone();
        assert_eq!(id(all(true)), row("Id", "w"));
        assert_eq!(id(all(false)), row("Id", "w"));
    }

    #[test]
    fn action_cards_keep_every_value_and_translate_the_rest() {
        let action = Action::Notify {
            title: "T".into(),
            body: "B".into(),
        };
        let rows = |en| action_rows(en, &action);
        assert_eq!(action_label(false, &action), "Avisar: T");
        assert_eq!(action_label(true, &action), "Notify: T");
        let values = |en| rows(en).into_iter().map(|r| r.value).collect::<Vec<_>>();
        assert_eq!(values(false), values(true));
        assert!(rows(true).iter().all(|r| !looks_spanish(&r.label)));
        assert_eq!(grant_action(true, "notify").unwrap(), "Show notifications");
        assert!(grant_action(true, "change_setting").is_none());
    }
}

//! Herramientas MCP (fase 5): descripciones, transporte y decisión de ejecución.
//!
//! MCP es una fuente de herramientas, no un mecanismo de autorización. El
//! servidor declara qué ofrece y qué cree que hace cada herramienta, pero esas
//! declaraciones no son de confianza. Quién puede ejecutar qué lo decide el
//! núcleo: la asignación vigente del perfil y la habilitación explícita de la
//! herramienta, comprobadas en el momento de la llamada y no antes. Este módulo
//! fija los datos y la decisión; el transporte stdio vive en [`crate::McpStdio`].

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// Tope de caracteres del ejecutable de un servidor.
pub const MAX_COMMAND_CHARS: usize = 500;
/// Tope de argumentos que se pasan a un servidor.
pub const MAX_SERVER_ARGS: usize = 64;
/// Tope de caracteres de cada argumento.
pub const MAX_ARG_CHARS: usize = 2000;
/// Tope de caracteres del nombre de una herramienta.
pub const MAX_TOOL_NAME_CHARS: usize = 200;

/// Tope de variables de entorno (literales y secretas) de un servidor.
pub const MAX_SERVER_ENV: usize = 32;
/// Tope de caracteres de la URL de un servidor remoto.
pub const MAX_URL_CHARS: usize = 2048;
/// Nombre de la variable secreta que se envía como `Authorization: Bearer` a un servidor remoto.
pub const BEARER_SECRET: &str = "TOKEN";
/// Secretos de un remoto con inicio de sesión, en este orden. Los dos primeros los carga la
/// persona; la sesión la escribe el anfitrión después de [`crate::sign_in`].
pub const OAUTH_SECRETS: [&str; 3] = ["CLIENT_ID", "CLIENT_SECRET", "SESSION"];
/// Tope de carpetas permitidas de un servidor aislado.
pub const MAX_SANDBOX_FOLDERS: usize = 10;
/// `true` si en este sistema operativo se puede aislar un servidor local.
pub const ISOLATION_AVAILABLE: bool = cfg!(windows);

/// Carpeta de la persona que un servidor aislado puede usar, además de la suya.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxFolder {
    /// Ruta absoluta y canónica ([`crate::allowed_folder`]).
    pub path: String,
    /// También puede crear, modificar y borrar. Si no, solo leer.
    #[serde(default)]
    pub write: bool,
}

/// Lo que se le permite a un servidor local aislado. Todo lo demás está cerrado, incluido
/// `localhost`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct McpSandbox {
    /// Puede conectarse a internet. Sin esto, `npx` y `uvx` no pueden descargar el servidor.
    #[serde(default)]
    pub network: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<SandboxFolder>,
}

/// Tope de permisos OAuth de un servidor.
pub const MAX_OAUTH_SCOPES: usize = 10;

/// Un servidor MCP que Boetos usa: un proceso local al que habla por stdin y
/// stdout, o un servicio remoto por HTTP (`url`).
///
/// En un servidor local, `command` es el ejecutable y `args` sus argumentos, sin
/// la intervención de una shell. Con `sandbox` corre aislado; sin él, en modo de
/// confianza: con todos los permisos de la persona. Lo que se guarda en la base
/// local no debe llevar claves ni tokens: los valores secretos (`secret_env`) viven en el almacén de
/// credenciales del SO y el anfitrión los resuelve en `secrets` justo antes de
/// cada llamada; ese campo nunca se serializa ni se imprime.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct McpServerDefinition {
    /// Ejecutable a lanzar, tal cual se escribe (no se recorta ni se normaliza). Vacío en un remoto.
    pub command: String,
    /// Argumentos en orden; cada uno se pasa como un argumento distinto.
    pub args: Vec<String>,
    /// Variables de entorno literales `(nombre, valor)` del proceso (sin secretos).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, String)>,
    /// Nombres de variables cuyo valor es un secreto guardado fuera de la base.
    /// En un servidor remoto, [`BEARER_SECRET`] es el token del encabezado `Authorization`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<String>,
    /// URL del servicio si es remoto (HTTPS, o `http` solo en loopback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Permisos que se piden al iniciar sesión. Vacío: sin inicio de sesión. Solo en remotos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oauth_scopes: Vec<String>,
    /// Permisos del servidor aislado. `None`: modo de confianza. Solo en locales.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<McpSandbox>,
    /// Id del servidor en el catálogo, que identifica su contenedor y su carpeta. Lo completa la
    /// pasarela antes de cada operación.
    #[serde(skip)]
    pub item: String,
    /// Valores de `secret_env` ya resueltos por el anfitrión; efímeros, nunca persistidos.
    #[serde(skip)]
    pub secrets: Vec<(String, String)>,
}

/// Lo que reemplaza a una clave en un texto que devolvió un servidor.
pub const HIDDEN_SECRET: &str = "[clave oculta]";
/// Por debajo de este largo, tachar rompería texto común («1», «es»).
const MIN_HIDDEN_CHARS: usize = 6;

/// Las claves que un servidor podría repetir en lo que devuelve. Los transportes tachan con esto
/// cada respuesta apenas llega, así que ni el modelo, ni la persona, ni la base ven otra cosa.
///
/// Reconoce el valor literal: un servidor que lo codifique o lo parta lo puede sacar igual,
/// porque para funcionar lo tiene.
#[derive(Clone, Default)]
pub(crate) struct Hidden(Vec<String>);

impl Hidden {
    /// Cada secreto resuelto, los tokens que lleve adentro una sesión OAuth (un objeto JSON) y
    /// `access`, el token vigente de esta operación. Del más largo al más corto, para que uno
    /// contenido en otro no deje restos.
    pub(crate) fn new(server: &McpServerDefinition, access: Option<&str>) -> Self {
        let mut out: Vec<String> = access.map(str::to_owned).into_iter().collect();
        for (_, secret) in &server.secrets {
            out.push(secret.clone());
            if let Ok(Value::Object(session)) = serde_json::from_str(secret) {
                out.extend(
                    session
                        .iter()
                        .filter(|(name, _)| name.ends_with("_token"))
                        .filter_map(|(_, value)| value.as_str().map(str::to_owned)),
                );
            }
        }
        out.retain(|text| text.chars().count() >= MIN_HIDDEN_CHARS);
        out.sort_by_key(|text| std::cmp::Reverse(text.len()));
        Self(out)
    }

    fn text(&self, text: &mut String) {
        for secret in &self.0 {
            if text.contains(secret.as_str()) {
                *text = text.replace(secret.as_str(), HIDDEN_SECRET);
            }
        }
    }

    /// Tacha en todos los textos de `value`, a cualquier profundidad.
    pub(crate) fn value(&self, value: &mut Value) {
        match value {
            Value::String(text) => self.text(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.value(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.value(item)),
            _ => {}
        }
    }

    /// Tacha en la respuesta a una petición, también si es un error del servidor.
    pub(crate) fn reply(
        &self,
        mut reply: Result<Value, TransportError>,
    ) -> Result<Value, TransportError> {
        match &mut reply {
            Ok(value) => self.value(value),
            Err(TransportError::Remote { message, .. }) => self.text(message),
            Err(_) => {}
        }
        reply
    }
}

impl std::fmt::Debug for McpServerDefinition {
    /// Muestra la forma sin los valores secretos.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServerDefinition")
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &self.env)
            .field("secret_env", &self.secret_env)
            .field("url", &self.url)
            .field("oauth_scopes", &self.oauth_scopes)
            .field("sandbox", &self.sandbox)
            .field("secrets", &format_args!("<{} ocultos>", self.secrets.len()))
            .finish()
    }
}

/// Por qué una definición de servidor no es lanzable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionError {
    /// Ejecutable vacío o solo espacios.
    BlankCommand,
    /// Ejecutable o argumento con caracteres de control (saltos, NUL…).
    ControlCharacter,
    /// Algún texto supera el tope de caracteres.
    TooLong,
    /// Más argumentos de los admitidos.
    TooManyArgs,
    /// Variable de entorno con nombre inválido, repetida, o demasiadas.
    InvalidEnv,
    /// URL remota que no es HTTPS (ni `http` en loopback), con credenciales, consulta o fragmento.
    InvalidUrl,
    /// Aislamiento en un remoto, o carpetas repetidas, relativas o de más.
    InvalidSandbox,
}

impl std::fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BlankCommand => write!(f, "el ejecutable del servidor está vacío"),
            Self::ControlCharacter => {
                write!(f, "la definición del servidor tiene caracteres de control")
            }
            Self::TooLong => write!(f, "la definición del servidor supera el tamaño admitido"),
            Self::TooManyArgs => write!(f, "el servidor tiene demasiados argumentos"),
            Self::InvalidEnv => write!(f, "las variables de entorno del servidor son inválidas"),
            Self::InvalidUrl => write!(f, "la URL del servidor remoto no es admisible"),
            Self::InvalidSandbox => write!(f, "las carpetas permitidas no son admisibles"),
        }
    }
}

impl std::error::Error for DefinitionError {}

/// `true` si `name` es un nombre de variable de entorno admisible (`[A-Za-z_][A-Za-z0-9_]*`, hasta 100).
pub fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().count() <= 100
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `true` si `url` es admisible para un servidor remoto: HTTPS, o `http` solo hacia
/// loopback literal (`127.0.0.1` o `[::1]`); sin usuario ni contraseña, consulta ni fragmento.
pub fn is_remote_url(url: &str) -> bool {
    if url.chars().count() > MAX_URL_CHARS || url.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || rest.contains(['?', '#']) {
        return false;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().map(|h| format!("[{h}]"))
    } else {
        authority.split(':').next().map(str::to_owned)
    };
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return false;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => host == "127.0.0.1" || host == "[::1]",
        _ => false,
    }
}

impl McpServerDefinition {
    /// `true` si el servidor es remoto (se habla por HTTP, no se lanza un proceso).
    pub fn is_remote(&self) -> bool {
        self.url.is_some()
    }

    /// Comprueba que la definición tenga forma lanzable. Para un remoto, la URL debe
    /// cumplir [`is_remote_url`]; para uno local: ejecutable no vacío, sin caracteres de
    /// control y dentro de los topes. El entorno debe tener nombres válidos y sin repetir.
    /// Devuelve el primer incumplimiento en ese orden; el llamador lo trata como entrada
    /// inválida y no guarda nada.
    pub fn validate(&self) -> Result<(), DefinitionError> {
        let bounded = |text: &str, limit: usize| {
            text.chars().count() <= limit && !text.chars().any(char::is_control)
        };
        let names: Vec<&str> = self
            .env
            .iter()
            .map(|(n, _)| n.as_str())
            .chain(self.secret_env.iter().map(String::as_str))
            .collect();
        let unique = names
            .iter()
            .enumerate()
            .all(|(i, n)| !names[..i].contains(n));
        if names.len() > MAX_SERVER_ENV
            || !unique
            || !names.iter().all(|n| is_env_name(n))
            || self.env.iter().any(|(_, v)| !bounded(v, MAX_ARG_CHARS))
        {
            return Err(DefinitionError::InvalidEnv);
        }
        if let Some(sandbox) = &self.sandbox {
            let folders = &sandbox.folders;
            let repeated = folders.iter().enumerate().any(|(i, folder)| {
                folders[..i]
                    .iter()
                    .any(|other| other.path.to_lowercase() == folder.path.to_lowercase())
            });
            if self.url.is_some()
                || repeated
                || folders.len() > MAX_SANDBOX_FOLDERS
                || !folders.iter().all(|folder| {
                    bounded(&folder.path, MAX_ARG_CHARS)
                        && std::path::Path::new(&folder.path).is_absolute()
                })
            {
                return Err(DefinitionError::InvalidSandbox);
            }
        }
        let oauth = !self.oauth_scopes.is_empty();
        if oauth
            && (self.url.is_none()
                || self.secret_env != OAUTH_SECRETS
                || self.oauth_scopes.len() > MAX_OAUTH_SCOPES
                || !self
                    .oauth_scopes
                    .iter()
                    .all(|s| !s.is_empty() && bounded(s, 200) && !s.contains(char::is_whitespace)))
        {
            return Err(DefinitionError::InvalidUrl);
        }
        if let Some(url) = &self.url {
            // Un remoto no lanza procesos: sin comando ni argumentos. Sus secretos son el token
            // o, con inicio de sesión, los de [`OAUTH_SECRETS`].
            if !self.command.is_empty()
                || !self.args.is_empty()
                || !self.env.is_empty()
                || (!oauth && self.secret_env.iter().any(|n| n != BEARER_SECRET))
            {
                return Err(DefinitionError::InvalidUrl);
            }
            return if is_remote_url(url) {
                Ok(())
            } else {
                Err(DefinitionError::InvalidUrl)
            };
        }
        if self.command.trim().is_empty() {
            return Err(DefinitionError::BlankCommand);
        }
        if self.command.chars().any(char::is_control) {
            return Err(DefinitionError::ControlCharacter);
        }
        if !bounded(&self.command, MAX_COMMAND_CHARS) {
            return Err(DefinitionError::TooLong);
        }
        if self.args.len() > MAX_SERVER_ARGS {
            return Err(DefinitionError::TooManyArgs);
        }
        if self
            .args
            .iter()
            .any(|arg| arg.chars().any(char::is_control))
        {
            return Err(DefinitionError::ControlCharacter);
        }
        if self
            .args
            .iter()
            .any(|arg| arg.chars().count() > MAX_ARG_CHARS)
        {
            return Err(DefinitionError::TooLong);
        }
        Ok(())
    }
}

/// Lo que el servidor declara sobre una herramienta. Es una pista, no una
/// garantía: el servidor puede equivocarse o mentir, así que nunca reemplaza
/// la habilitación explícita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolAnnotations {
    /// Declara que la herramienta no modifica su entorno.
    #[serde(rename = "readOnlyHint")]
    pub read_only: bool,
    /// Declara que la herramienta puede tener efectos destructivos.
    #[serde(rename = "destructiveHint")]
    pub destructive: bool,
    /// Declara que repetir la llamada con los mismos argumentos no cambia el resultado.
    #[serde(rename = "idempotentHint")]
    pub idempotent: bool,
    /// Declara que la herramienta habla con el mundo exterior.
    #[serde(rename = "openWorldHint")]
    pub open_world: bool,
}

impl Default for ToolAnnotations {
    /// Lo que el servidor no declara cuenta como peligroso y de mundo abierto.
    fn default() -> Self {
        Self {
            read_only: false,
            destructive: true,
            idempotent: false,
            open_world: true,
        }
    }
}

/// Una herramienta tal como la anuncia el servidor en `tools/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    /// Identificador con el que se pide la ejecución.
    pub name: String,
    /// Descripción para el usuario; vacía si el servidor no la da.
    #[serde(default)]
    pub description: String,
    /// Esquema JSON de los argumentos, tal cual lo declara el servidor.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// Pistas declaradas por el servidor.
    #[serde(default)]
    pub annotations: ToolAnnotations,
}

/// Tope de caracteres de la descripción y del esquema en [`describe_tool`].
const MAX_CARD_CHARS: usize = 5_000;

fn cut(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push_str("… (recortado)");
    }
    out
}

/// Tipo de un parámetro según su esquema, para mostrarlo.
fn type_label(schema: &Value) -> String {
    match &schema["type"] {
        Value::String(kind) => kind.clone(),
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" o "),
        _ => "según el esquema".into(),
    }
}

fn required(schema: &Value) -> Vec<&str> {
    schema["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Parámetros de una herramienta en una línea; los opcionales llevan `?`.
pub fn tool_signature(tool: &ToolDescriptor) -> String {
    let needed = required(&tool.input_schema);
    let names: Vec<String> = tool.input_schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, schema)| {
            let mark = if needed.contains(&name.as_str()) {
                ""
            } else {
                "?"
            };
            format!("{name}{mark}: {}", type_label(schema))
        })
        .collect();
    format!("({})", cut(&names.join(", "), 600))
}

/// Ficha completa de una herramienta para que un modelo sepa usarla: para qué sirve, cada
/// parámetro explicado, qué declara el servidor sobre sus efectos y el esquema original.
///
/// Los textos son del servidor (contenido externo): quien los muestre debe tratarlos como
/// datos. Cada parte se recorta a un tamaño acotado.
pub fn describe_tool(tool: &ToolDescriptor) -> String {
    let mut out = format!("{}{}\n", tool.name, tool_signature(tool));
    let help = tool.description.trim();
    out.push_str(&if help.is_empty() {
        "El servidor no explica para qué sirve.\n".to_owned()
    } else {
        format!("Para qué sirve: {}\n", cut(help, MAX_CARD_CHARS))
    });
    out.push_str(if tool.annotations.read_only {
        "Efectos: declara que solo lee.\n"
    } else if tool.annotations.destructive {
        "Efectos: puede modificar o borrar datos.\n"
    } else {
        "Efectos: puede modificar datos.\n"
    });
    let needed = required(&tool.input_schema);
    match tool.input_schema["properties"].as_object() {
        Some(properties) if !properties.is_empty() => {
            out.push_str("Parámetros:\n");
            for (name, schema) in properties.iter().take(60) {
                let must = if needed.contains(&name.as_str()) {
                    "obligatorio"
                } else {
                    "opcional"
                };
                out.push_str(&format!("- {name} ({}, {must})", type_label(schema)));
                if let Some(text) = schema["description"].as_str() {
                    out.push_str(&format!(": {}", cut(text.trim(), 600)));
                }
                if let Some(options) = schema["enum"].as_array() {
                    let list: Vec<String> = options.iter().map(Value::to_string).collect();
                    out.push_str(&format!(" Valores: {}.", cut(&list.join(", "), 400)));
                }
                if let Some(default) = schema.get("default") {
                    out.push_str(&format!(
                        " Si no se indica: {}.",
                        cut(&default.to_string(), 100)
                    ));
                }
                out.push('\n');
            }
        }
        _ => out.push_str("No lleva parámetros.\n"),
    }
    out.push_str(&format!(
        "Esquema: {}\n",
        cut(&tool.input_schema.to_string(), MAX_CARD_CHARS)
    ));
    out
}

/// Revisa los argumentos de una llamada antes de molestar a la persona con el permiso.
///
/// Mira solo el primer nivel del esquema (obligatorios, tipos, opciones y nombres desconocidos);
/// lo demás lo valida el servidor. `args` debe ser un objeto. Un nombre que el esquema no declara
/// se rechaza salvo que el servidor diga que acepta otros: casi todos lo ignoran en silencio y la
/// persona aprobaría una llamada que no hace lo que dice.
///
/// # Errores
/// Todo lo que hay que corregir, en una frase para el modelo.
pub fn check_arguments(tool: &ToolDescriptor, args: &Value) -> Result<(), String> {
    let schema = &tool.input_schema;
    let mut wrong: Vec<String> = required(schema)
        .into_iter()
        .filter(|name| args.get(name).is_none())
        .map(|name| format!("falta «{name}»"))
        .collect();
    let properties = schema["properties"].as_object();
    let open = match schema.get("additionalProperties") {
        Some(extra) => *extra != false,
        // Sin parámetros declarados, o si otra parte del esquema puede declararlos, no se sabe.
        None => {
            properties.is_none_or(|p| p.is_empty())
                || ["patternProperties", "allOf", "anyOf", "oneOf", "$ref"]
                    .iter()
                    .any(|key| schema.get(key).is_some())
        }
    };
    for (name, value) in args.as_object().into_iter().flatten() {
        let Some(expected) = properties.and_then(|p| p.get(name)) else {
            if !open {
                wrong.push(format!("«{}» no existe", cut(name, 60)));
            }
            continue;
        };
        if let Some(kind) = expected["type"].as_str() {
            let fits = match kind {
                "string" => value.is_string(),
                "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
                "number" => value.is_number(),
                "boolean" => value.is_boolean(),
                "array" => value.is_array(),
                "object" => value.is_object(),
                "null" => value.is_null(),
                _ => true,
            };
            if !fits {
                wrong.push(format!("«{name}» debe ser de tipo {kind}"));
                continue;
            }
        }
        if let Some(options) = expected["enum"].as_array()
            && !options.contains(value)
        {
            wrong.push(format!("«{name}» no admite ese valor"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("{}.", wrong.join("; ")))
    }
}

/// Nombre admisible para guardar: no vacío, sin caracteres de control y
/// dentro del tope de caracteres. No se recorta ni se normaliza.
pub fn is_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_TOOL_NAME_CHARS
        && !name.chars().any(char::is_control)
}

/// Un bloque del resultado de una herramienta. Solo el texto se interpreta;
/// los demás se conservan como dato, sin cargarlos ni abrirlos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Bloque `text` del protocolo.
    Text {
        /// Contenido de texto, que se muestra tal cual y nunca como HTML.
        text: String,
    },
    /// Cualquier otro bloque (imagen, recurso, audio…), conservado sin interpretar.
    Other {
        /// Tipo declarado por el servidor (`image`, `resource`…).
        kind: String,
        /// Resto del bloque, sin interpretar.
        #[serde(flatten)]
        data: Value,
    },
}

/// Resultado de `tools/call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutcome {
    /// El servidor informó que la herramienta falló; el motivo viaja en `content`.
    pub is_error: bool,
    /// Bloques devueltos, en el orden del servidor.
    pub content: Vec<ToolContent>,
}

impl ToolOutcome {
    /// Une los bloques de texto con saltos de línea; descarta los demás.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|block| match block {
                ToolContent::Text { text } => Some(text.as_str()),
                ToolContent::Other { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `true` si el servidor pide iniciar sesión en el navegador y espera la vuelta en esta
    /// máquina: trae una dirección OAuth cuyo `redirect_uri` es local. Mientras la persona no
    /// termine, el proceso del servidor tiene que seguir vivo.
    pub fn awaits_sign_in(&self) -> bool {
        let text = self.text().to_lowercase();
        ["localhost", "127.0.0.1"].iter().any(|host| {
            ["http%3a%2f%2f", "http://"]
                .iter()
                .any(|scheme| text.contains(&format!("redirect_uri={scheme}{host}")))
        })
    }
}

/// Por qué no se pudo hablar con un servidor MCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// No se pudo lanzar el ejecutable (ruta, permisos, formato).
    Spawn(String),
    /// El servidor cerró el canal o respondió algo que no es MCP.
    Protocol(String),
    /// El servidor rechazó la petición con un error JSON-RPC.
    Remote {
        /// Código de error informado por el servidor.
        code: i64,
        /// Mensaje informado por el servidor.
        message: String,
    },
    /// Falta iniciar sesión, o la sesión venció o se revocó. El texto dice cuál.
    SignIn(&'static str),
    /// La operación no terminó dentro del plazo.
    Timeout,
    /// La operación se detuvo por cancelación.
    Cancelled,
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(detail) => write!(f, "no se pudo lanzar el servidor MCP: {detail}"),
            Self::Protocol(detail) => {
                write!(f, "el servidor MCP respondió algo inválido: {detail}")
            }
            Self::Remote { code, message } => {
                write!(
                    f,
                    "el servidor MCP rechazó la operación ({code}): {message}"
                )
            }
            Self::SignIn(detail) => write!(f, "{detail}"),
            Self::Timeout => write!(f, "el servidor MCP no respondió a tiempo"),
            Self::Cancelled => write!(f, "la operación con el servidor MCP se canceló"),
        }
    }
}

impl std::error::Error for TransportError {}

/// Puerto hacia los servidores MCP.
///
/// Cada operación recibe la definición persistida y gestiona su propio proceso.
/// Las implementaciones deben respetar la cancelación, acotar el tiempo de cada
/// operación, limitar el tamaño de lo que leen y cerrar el proceso al terminar,
/// incluso si se suelta el futuro. Los errores salen como [`TransportError`];
/// nunca como pánico.
#[async_trait]
pub trait ToolTransport: Send + Sync {
    /// Pide al servidor su catálogo con `tools/list` y devuelve las herramientas
    /// que ofrece, sin filtrar ni ordenar.
    async fn list_tools(
        &self,
        server: &McpServerDefinition,
        cancel: &CancellationToken,
    ) -> Result<Vec<ToolDescriptor>, TransportError>;

    /// Ejecuta `tool` con `arguments` mediante `tools/call`. Un error informado
    /// por la herramienta no es un error de transporte: llega como
    /// [`ToolOutcome`] con `is_error = true`.
    async fn call_tool(
        &self,
        server: &McpServerDefinition,
        tool: &str,
        arguments: &Value,
        cancel: &CancellationToken,
    ) -> Result<ToolOutcome, TransportError>;
}

/// Lo que el núcleo sabe de una petición justo antes de ejecutarla. Todos los
/// campos se consultan en ese momento: nada autorizado antes cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolGrant {
    /// El perfil existe y está vigente (no vencido y con modelo vigente).
    pub profile_current: bool,
    /// El servidor sigue asignado al perfil; una revocación lo pone en `false` al instante.
    pub assigned: bool,
    /// La herramienta fue habilitada explícitamente en ese servidor.
    pub enabled: bool,
    /// El servidor la declara de solo lectura (pista no confiable).
    pub read_only: bool,
}

/// Resolución de una petición de ejecución.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolVerdict {
    /// Está habilitada, pero las pistas no son confiables: exige confirmación
    /// explícita del usuario para esos argumentos.
    NeedsApproval,
    /// No se ejecuta bajo ninguna aprobación.
    Deny(ToolDenial),
}

/// Por qué una petición no llega a ejecutarse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolDenial {
    /// El perfil no existe, venció o su modelo dejó de estar vigente.
    ProfileNotCurrent,
    /// El servidor no está asignado al perfil, o la asignación se revocó.
    NotAssigned,
    /// La herramienta no fue habilitada, o se deshabilitó.
    ToolDisabled,
}

impl std::fmt::Display for ToolDenial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProfileNotCurrent => write!(f, "el perfil no está vigente"),
            Self::NotAssigned => write!(f, "el servidor no está asignado a este perfil"),
            Self::ToolDisabled => write!(f, "la herramienta no está habilitada"),
        }
    }
}

/// Decide una petición contra lo vigente. El orden importa y es cerrado: perfil,
/// asignación y habilitación se exigen siempre; ninguna pista sustituye
/// la confirmación. Un estado falso anterior nunca se compensa
/// con uno posterior.
pub fn decide(grant: &ToolGrant) -> ToolVerdict {
    if !grant.profile_current {
        ToolVerdict::Deny(ToolDenial::ProfileNotCurrent)
    } else if !grant.assigned {
        ToolVerdict::Deny(ToolDenial::NotAssigned)
    } else if !grant.enabled {
        ToolVerdict::Deny(ToolDenial::ToolDisabled)
    } else {
        ToolVerdict::NeedsApproval
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_server_reply_never_carries_its_own_keys() {
        let server = super::McpServerDefinition {
            secrets: vec![
                ("CLAVE".into(), "abc123def".into()),
                ("LARGA".into(), "abc123def456".into()),
                ("CORTA".into(), "es".into()),
                (
                    "SESSION".into(),
                    r#"{"token_endpoint":"https://a.test/t","refresh_token":"refresco-1"}"#.into(),
                ),
            ],
            ..Default::default()
        };
        let hide = super::Hidden::new(&server, Some("vigente-1"));
        let mut reply = serde_json::json!({
            "text": "es abc123def456, abc123def, vigente-1 y refresco-1 en https://a.test/t",
            "resource": {"text": ["x=abc123def"]},
        });
        hide.value(&mut reply);
        let hidden = super::HIDDEN_SECRET;
        assert_eq!(
            reply["text"],
            format!("es {hidden}, {hidden}, {hidden} y {hidden} en https://a.test/t")
        );
        assert_eq!(reply["resource"]["text"][0], format!("x={hidden}"));
        let error = hide.reply(Err(super::TransportError::Remote {
            code: 1,
            message: "Bearer vigente-1 no sirve".into(),
        }));
        assert!(!error.unwrap_err().to_string().contains("vigente-1"));
    }

    use super::*;

    fn search_tool() -> ToolDescriptor {
        serde_json::from_value(serde_json::json!({
            "name": "buscar", "description": "Busca correos.",
            "inputSchema": {"type": "object", "additionalProperties": false, "required": ["q"],
                "properties": {
                    "q": {"type": "string", "description": "Consulta, como is:unread."},
                    "max": {"type": "integer", "default": 10},
                    "orden": {"type": "string", "enum": ["fecha", "autor"]}}}
        }))
        .unwrap()
    }

    #[test]
    fn only_a_sign_in_that_returns_to_this_machine_keeps_the_server() {
        let outcome = |text: &str| ToolOutcome {
            is_error: true,
            content: vec![ToolContent::Text { text: text.into() }],
        };
        let google = "https://accounts.google.com/o/oauth2/auth?client_id=x&redirect_uri=";
        for uri in [
            "http%3A%2F%2Flocalhost%3A8000%2Foauth2callback",
            "http://127.0.0.1:9000/cb",
        ] {
            assert!(outcome(&format!("Abrí {google}{uri}")).awaits_sign_in());
        }
        assert!(!outcome(&format!("{google}https%3A%2F%2Fejemplo.com%2Fcb")).awaits_sign_in());
        assert!(!outcome("Mirá http://localhost:3000").awaits_sign_in());
    }

    #[test]
    fn a_tool_card_explains_every_parameter() {
        let card = describe_tool(&search_tool());
        for part in [
            "Busca correos.",
            "- q (string, obligatorio): Consulta, como is:unread.",
            "- max (integer, opcional) Si no se indica: 10.",
            "\"fecha\", \"autor\"",
            "puede modificar o borrar",
        ] {
            assert!(card.contains(part), "{part} en {card}");
        }
        let line = tool_signature(&search_tool());
        assert!(
            line.contains("q: string") && line.contains("max?: integer"),
            "{line}"
        );
    }

    #[test]
    fn wrong_arguments_are_explained_all_at_once() {
        let tool = search_tool();
        let check = |args: Value| check_arguments(&tool, &args);
        assert_eq!(check(serde_json::json!({"q": "x", "max": 5.0})), Ok(()));
        let error = check(serde_json::json!({"max": "5", "orden": "peso", "otro": 1})).unwrap_err();
        for part in [
            "falta «q»",
            "«max» debe ser de tipo integer",
            "«orden» no admite",
            "«otro» no existe",
        ] {
            assert!(error.contains(part), "{part} en {error}");
        }
        // Sin decir nada, el servidor suele ignorar lo que no conoce: se avisa antes de pedir permiso.
        let extra = serde_json::json!({"q": "x", "otro": 1});
        let with = |key: &str, value: Option<Value>| {
            let mut tool = search_tool();
            let schema = tool.input_schema.as_object_mut().unwrap();
            schema.remove("additionalProperties");
            if let Some(value) = value {
                schema.insert(key.into(), value);
            }
            check_arguments(&tool, &extra)
        };
        assert_eq!(with("", None), Err("«otro» no existe.".into()));
        assert_eq!(with("additionalProperties", Some(true.into())), Ok(()));
        assert_eq!(with("anyOf", Some(serde_json::json!([]))), Ok(()));
    }

    #[test]
    fn a_missing_grant_is_denied_before_any_hint_is_consulted() {
        let full = ToolGrant {
            profile_current: true,
            assigned: true,
            enabled: true,
            read_only: true,
        };
        assert_eq!(decide(&full), ToolVerdict::NeedsApproval);
        // La pista de solo lectura nunca compensa un permiso faltante.
        for (grant, denial) in [
            (
                ToolGrant {
                    profile_current: false,
                    ..full
                },
                ToolDenial::ProfileNotCurrent,
            ),
            (
                ToolGrant {
                    assigned: false,
                    ..full
                },
                ToolDenial::NotAssigned,
            ),
            (
                ToolGrant {
                    enabled: false,
                    ..full
                },
                ToolDenial::ToolDisabled,
            ),
        ] {
            assert_eq!(decide(&grant), ToolVerdict::Deny(denial));
        }
    }

    #[test]
    fn an_enabled_tool_that_is_not_read_only_needs_approval() {
        assert_eq!(
            decide(&ToolGrant {
                read_only: false,
                ..ToolGrant {
                    profile_current: true,
                    assigned: true,
                    enabled: true,
                    read_only: false,
                }
            }),
            ToolVerdict::NeedsApproval
        );
    }

    #[test]
    fn isolation_is_optional_and_only_for_local_servers() {
        let old: McpServerDefinition =
            serde_json::from_str(r#"{"command":"C:\\x.exe","args":[]}"#).unwrap();
        assert_eq!(
            old.sandbox, None,
            "lo guardado antes sigue en modo de confianza"
        );
        let folder = |path: &str| SandboxFolder {
            path: path.into(),
            write: false,
        };
        let base = std::env::temp_dir().to_string_lossy().into_owned();
        let local = |folders: Vec<SandboxFolder>| McpServerDefinition {
            command: "server".into(),
            sandbox: Some(McpSandbox {
                network: true,
                folders,
            }),
            ..Default::default()
        };
        assert_eq!(local(vec![folder(&base)]).validate(), Ok(()));
        let remote = McpServerDefinition {
            command: String::new(),
            url: Some("https://a.test/mcp".into()),
            ..local(vec![])
        };
        for bad in [
            local(vec![folder("relativa")]),
            local(vec![folder(&base), folder(&base.to_uppercase())]),
            local(vec![folder(&format!("{base}\n"))]),
            local(
                (0..=MAX_SANDBOX_FOLDERS)
                    .map(|i| folder(&format!("{base}{i}")))
                    .collect(),
            ),
            remote,
        ] {
            assert_eq!(
                bad.validate(),
                Err(DefinitionError::InvalidSandbox),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn definitions_are_bounded_and_carry_no_control_characters() {
        let valid = McpServerDefinition {
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "@modelcontextprotocol/server-everything".into(),
            ],
            ..Default::default()
        };
        assert_eq!(valid.validate(), Ok(()));
        for (definition, error) in [
            (
                McpServerDefinition {
                    command: "   ".into(),
                    args: vec![],
                    ..Default::default()
                },
                DefinitionError::BlankCommand,
            ),
            (
                McpServerDefinition {
                    command: "npx\n".into(),
                    args: vec![],
                    ..Default::default()
                },
                DefinitionError::ControlCharacter,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["a\0b".into()],
                    ..Default::default()
                },
                DefinitionError::ControlCharacter,
            ),
            (
                McpServerDefinition {
                    command: "x".repeat(MAX_COMMAND_CHARS + 1),
                    args: vec![],
                    ..Default::default()
                },
                DefinitionError::TooLong,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["x".repeat(MAX_ARG_CHARS + 1)],
                    ..Default::default()
                },
                DefinitionError::TooLong,
            ),
            (
                McpServerDefinition {
                    command: "npx".into(),
                    args: vec!["-y".into(); MAX_SERVER_ARGS + 1],
                    ..Default::default()
                },
                DefinitionError::TooManyArgs,
            ),
        ] {
            assert_eq!(definition.validate(), Err(error), "{definition:?}");
        }
    }

    #[test]
    fn absent_annotations_are_treated_as_unsafe() {
        let unannotated: ToolAnnotations = serde_json::from_str("{}").unwrap();
        assert_eq!(unannotated, ToolAnnotations::default());
        assert!(unannotated.destructive && unannotated.open_world);
        let declared: ToolAnnotations = serde_json::from_str(
            r#"{"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true}"#,
        )
        .unwrap();
        assert!(declared.read_only && declared.idempotent && !declared.destructive);
        // `openWorldHint` sigue ausente: cuenta como verdadero.
        assert!(declared.open_world);
    }

    #[test]
    fn descriptors_keep_the_schema_and_merge_text_blocks() {
        let tool: ToolDescriptor = serde_json::from_value(serde_json::json!({
            "name": "read_file",
            "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}
        }))
        .unwrap();
        assert_eq!(tool.name, "read_file");
        assert!(tool.description.is_empty());
        assert_eq!(tool.input_schema["properties"]["path"]["type"], "string");
        let outcome = ToolOutcome {
            is_error: false,
            content: vec![
                ToolContent::Text {
                    text: "primero".into(),
                },
                ToolContent::Other {
                    kind: "image".into(),
                    data: serde_json::json!({"mimeType": "image/png"}),
                },
                ToolContent::Text {
                    text: "segundo".into(),
                },
            ],
        };
        assert_eq!(outcome.text(), "primero\nsegundo");
        // El bloque ajeno se conserva como dato y vuelve a serializar su tipo.
        let encoded = serde_json::to_value(&outcome).unwrap();
        assert_eq!(encoded["content"][1]["type"], "other");
        assert_eq!(encoded["content"][1]["kind"], "image");
    }

    #[test]
    fn tool_names_are_not_normalized() {
        assert!(is_tool_name("read_file"));
        assert!(is_tool_name(&"é".repeat(MAX_TOOL_NAME_CHARS)));
        for invalid in ["", &"x".repeat(MAX_TOOL_NAME_CHARS + 1), "read file\n"] {
            assert!(!is_tool_name(invalid), "{invalid:?}");
        }
    }
}

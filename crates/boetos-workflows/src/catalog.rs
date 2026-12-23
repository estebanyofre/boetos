//! Catálogo de componentes: qué nodos y disparadores existen y cómo se usan.
//!
//! Cada componente es una ficha ([`ComponentSpec`]) con su esquema de
//! parámetros, la forma de su salida, un ejemplo, su riesgo y los permisos que
//! exige. El catálogo es lo que valida un workflow ([`crate::validate`]), lo que
//! busca el agente ([`crate::search`]) y lo que ofrece la paleta del editor.
//!
//! Los parámetros de un componente son lo que quien arma el workflow configura:
//! no hay un `inputs_schema` aparte porque los datos de entrada de un nodo se
//! leen por expresión desde `nodes.*`, `inputs.*`, etc. (ver [`crate::expr`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;

use crate::model::split_kind;

/// Agrupación para navegar y filtrar el catálogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Trigger,
    Flow,
    Data,
    Io,
    Ai,
    Integration,
    Human,
    Debug,
    /// Workflows de partida que el agente puede instanciar.
    Template,
}

impl Category {
    /// Nombre estable usado en filtros y en la búsqueda.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trigger => "trigger",
            Self::Flow => "flow",
            Self::Data => "data",
            Self::Io => "io",
            Self::Ai => "ai",
            Self::Integration => "integration",
            Self::Human => "human",
            Self::Debug => "debug",
            Self::Template => "template",
        }
    }

    /// Inversa de [`Category::as_str`].
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Trigger,
            Self::Flow,
            Self::Data,
            Self::Io,
            Self::Ai,
            Self::Integration,
            Self::Human,
            Self::Debug,
            Self::Template,
        ]
        .into_iter()
        .find(|category| category.as_str() == value)
    }
}

/// Qué puede causar un componente. Va de menor a mayor: el riesgo de un
/// workflow es el máximo de sus nodos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// Solo lee o calcula.
    Read,
    /// Avisa a la persona (aviso, voz, panel). No toca datos.
    Notify,
    /// Escribe en el equipo (archivos, estado persistente).
    LocalWrite,
    /// Envía datos fuera del equipo (red, proveedor de modelos, MCP remoto).
    External,
    /// Borra o no se puede deshacer.
    Destructive,
}

/// Permiso declarado en el workflow que un componente necesita.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PermissionNeed {
    /// `permissions.llm.max_tokens_per_run > 0`.
    Llm,
    /// `permissions.fs` con alguna ruta.
    Fs,
    /// `permissions.net` con algún dominio.
    Net,
    /// `permissions.mcp` con algún par `servidor:herramienta`.
    Mcp,
    /// `permissions.clipboard.read`.
    ClipboardRead,
    /// `permissions.clipboard.write`.
    ClipboardWrite,
    /// `permissions.apps` con algún programa.
    Apps,
    /// `permissions.mcp_resources` con algún `servidor:uri`.
    McpResources,
}

/// Ficha completa de un componente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct ComponentSpec {
    /// Identificador estable (`flow.if`).
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub type_id: String,
    /// Versión del componente; un cambio incompatible sube la versión.
    pub version: u32,
    pub category: Category,
    pub title: String,
    pub description: String,
    /// Palabras para la búsqueda (español e inglés).
    pub tags: Vec<String>,
    /// JSON Schema de los parámetros del nodo.
    pub params_schema: Value,
    /// Forma de lo que el nodo deja en `nodes.<id>.output`.
    pub outputs_schema: Value,
    /// Puertos de salida. Vacío = un único puerto implícito, `out`.
    pub ports: Vec<String>,
    /// Parámetros (ruta con puntos) que son una expresión, no una plantilla.
    pub expression_params: Vec<String>,
    /// Parámetros de ejemplo, válidos contra `params_schema`.
    pub examples: Vec<Value>,
    pub risk: Risk,
    pub needs: Vec<PermissionNeed>,
    /// El agente lo ve siempre, sin buscarlo.
    pub core: bool,
}

/// Lo mínimo para mostrar un resultado de búsqueda.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct ComponentSummary {
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub type_id: String,
    pub version: u32,
    pub category: Category,
    pub title: String,
    pub description: String,
    pub risk: Risk,
    pub core: bool,
}

impl ComponentSpec {
    fn new(type_id: &str, category: Category, title: &str, description: &str) -> Self {
        Self {
            type_id: type_id.into(),
            version: 1,
            category,
            title: title.into(),
            description: description.into(),
            tags: Vec::new(),
            params_schema: json!({"type": "object", "additionalProperties": false}),
            outputs_schema: json!({}),
            ports: Vec::new(),
            expression_params: Vec::new(),
            examples: Vec::new(),
            risk: Risk::Read,
            needs: Vec::new(),
            core: false,
        }
    }

    fn tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|tag| (*tag).into()).collect();
        self
    }

    /// `properties` y `required` con `additionalProperties: false`.
    fn params(mut self, properties: Value, required: &[&str]) -> Self {
        self.params_schema = json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        });
        self
    }

    fn schema(mut self, schema: Value) -> Self {
        self.params_schema = schema;
        self
    }

    fn outputs(mut self, schema: Value) -> Self {
        self.outputs_schema = schema;
        self
    }

    fn ports(mut self, ports: &[&str]) -> Self {
        self.ports = ports.iter().map(|port| (*port).into()).collect();
        self
    }

    fn exprs(mut self, paths: &[&str]) -> Self {
        self.expression_params = paths.iter().map(|path| (*path).into()).collect();
        self
    }

    fn example(mut self, params: Value) -> Self {
        self.examples.push(params);
        self
    }

    fn risk(mut self, risk: Risk) -> Self {
        self.risk = risk;
        self
    }

    fn needs(mut self, needs: &[PermissionNeed]) -> Self {
        self.needs = needs.to_vec();
        self
    }

    fn core(mut self) -> Self {
        self.core = true;
        self
    }

    /// Resumen para listas y resultados de búsqueda.
    pub fn summary(&self) -> ComponentSummary {
        ComponentSummary {
            type_id: self.type_id.clone(),
            version: self.version,
            category: self.category,
            title: self.title.clone(),
            description: self.description.clone(),
            risk: self.risk,
            core: self.core,
        }
    }

    /// Puertos de salida del nodo con esos `params`.
    ///
    /// Un componente sin puertos declarados tiene el implícito `out`. En
    /// `flow.switch` los puertos son los nombres de sus casos más `default`.
    pub fn output_ports(&self, params: &Value) -> Vec<String> {
        if self.type_id == "flow.switch" {
            let mut ports: Vec<String> = params
                .get("cases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|case| case.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .collect();
            ports.push("default".into());
            return ports;
        }
        if self.ports.is_empty() {
            vec!["out".into()]
        } else {
            self.ports.clone()
        }
    }

    /// Puertos cuyo subgrafo es un **cuerpo** que el nodo ejecuta por su cuenta
    /// (cero, una o varias veces) en vez de seguir el grafo principal.
    pub fn body_ports(&self) -> &'static [&'static str] {
        match self.type_id.as_str() {
            "flow.for_each" => &["each"],
            "flow.while" => &["body"],
            "flow.try" => &["try", "catch"],
            _ => &[],
        }
    }

    /// ¿Repite su cuerpo? Solo dentro de un bucle existe `loop.*`.
    pub fn is_loop(&self) -> bool {
        matches!(self.type_id.as_str(), "flow.for_each" | "flow.while")
    }

    /// ¿Lo resuelve el motor (cuerpos, sub-workflows, esperas) y no un nodo
    /// simple? En una ejecución en seco estos corren de verdad: no tienen efectos.
    pub fn is_control(&self) -> bool {
        self.type_id.starts_with("flow.")
    }
}

/// Registro de componentes por `(tipo, versión)`.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    components: BTreeMap<(String, u32), ComponentSpec>,
}

impl Catalog {
    /// Un catálogo sin componentes (para pruebas).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Agrega o reemplaza una ficha.
    pub fn register(&mut self, spec: ComponentSpec) {
        self.components
            .insert((spec.type_id.clone(), spec.version), spec);
    }

    /// Ficha de `tipo` en esa versión exacta.
    pub fn get(&self, type_id: &str, version: u32) -> Option<&ComponentSpec> {
        self.components.get(&(type_id.to_owned(), version))
    }

    /// Ficha de `tipo` o `tipo@versión` (sin `@` es la versión 1).
    pub fn resolve(&self, kind: &str) -> Option<&ComponentSpec> {
        let (name, version) = split_kind(kind)?;
        self.get(name, version)
    }

    /// Última versión registrada de un tipo.
    pub fn latest(&self, type_id: &str) -> Option<&ComponentSpec> {
        self.components
            .range((type_id.to_owned(), 0)..=(type_id.to_owned(), u32::MAX))
            .next_back()
            .map(|(_, spec)| spec)
    }

    /// Todas las fichas, ordenadas por tipo y versión.
    pub fn iter(&self) -> impl Iterator<Item = &ComponentSpec> {
        self.components.values()
    }

    pub fn len(&self) -> usize {
        self.components.len()
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// Componentes que el agente ve siempre, sin buscarlos.
    pub fn core(&self) -> Vec<&ComponentSpec> {
        self.iter().filter(|spec| spec.core).collect()
    }

    /// Catálogo con los componentes que trae Boetos.
    pub fn builtin() -> Self {
        let mut catalog = Self::empty();
        for spec in builtin_components() {
            catalog.register(spec);
        }
        catalog
    }
}

const DURATION: &str = "^[0-9]+(ms|s|m|h|d)$";
const IDENT: &str = "^[A-Za-z_][A-Za-z0-9_]{0,63}$";

fn duration(description: &str) -> Value {
    json!({"type": "string", "pattern": DURATION, "description": description})
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn expr(description: &str) -> Value {
    json!({"type": "string", "minLength": 1, "description": description})
}

/// Eventos de la app que un `trigger.hook` escucha y `flow.wait_for_event` espera.
const APP_EVENTS: [&str; 6] = [
    "app_started",
    "run_completed",
    "run_failed",
    "conversation_message",
    "workflow_finished",
    "workflow_failed",
];

/// Eventos que dejaron de existir. Un workflow guardado puede seguir nombrándolos: la
/// validación los explica en vez de decir solo que el valor no está en la lista.
pub(crate) const RETIRED_EVENTS: [&str; 3] = ["cli_finished", "cli_failed", "cli_stalled"];

fn builtin_components() -> Vec<ComponentSpec> {
    use Category::{Ai, Data, Flow, Human, Integration, Io, Trigger};
    use PermissionNeed::{Apps, ClipboardRead, ClipboardWrite, Fs, Llm, Mcp, McpResources, Net};
    let mut all = Vec::new();

    // --- Disparadores -------------------------------------------------------
    all.push(
        ComponentSpec::new(
            "trigger.manual",
            Trigger,
            "Manual",
            "Se ejecuta a mano desde la ventana de workflows. Los datos de entrada son los `inputs` del workflow.",
        )
        .tags(&["manual", "boton", "button", "ejecutar", "run now", "a mano"])
        .example(json!({}))
        .core(),
    );
    all.push(
        ComponentSpec::new(
            "trigger.agent",
            Trigger,
            "Invocado por el agente",
            "El agente lo ejecuta cuando lo pide la persona en el chat. Sin parámetros; usa los `inputs` del workflow.",
        )
        .tags(&["agente", "agent", "chat", "pedido", "invocar", "tool"])
        .example(json!({})),
    );
    all.push(
        ComponentSpec::new(
            "trigger.schedule",
            Trigger,
            "Programado (cron)",
            "Corre en horarios fijos con una expresión cron (hora local). `catchup` define qué hacer con los disparos perdidos si el equipo estuvo apagado o suspendido.",
        )
        .tags(&[
            "cron", "horario", "programar", "schedule", "cada dia", "diario", "todos los dias",
            "semanal", "mañana", "daily", "weekly", "hora",
        ])
        .params(
            json!({
                "cron": text("Cron de 5 campos, o 6 con segundos primero. Mínimo 60 s entre disparos."),
                "catchup": {"enum": ["skip", "once", "all"], "default": "once",
                    "description": "skip: descarta lo perdido; once: corre una vez al volver; all: recupera todo (con tope)."}
            }),
            &["cron"],
        )
        .example(json!({"cron": "0 9 * * 1-5", "catchup": "once"}))
        .core(),
    );
    all.push(
        ComponentSpec::new(
            "trigger.interval",
            Trigger,
            "Cada cierto tiempo",
            "Corre cada N minutos u horas, contado desde el último run.",
        )
        .tags(&[
            "intervalo",
            "cada",
            "every",
            "interval",
            "periodico",
            "repetir",
        ])
        .params(
            json!({"every": duration("Duración, por ejemplo `10m`. Mínimo `1m`.")}),
            &["every"],
        )
        .example(json!({"every": "30m"})),
    );
    all.push(
        ComponentSpec::new(
            "trigger.hook",
            Trigger,
            "Ante un evento de la app",
            "Corre cuando ocurre un evento de Boetos: arranque, fin o fallo de una ejecución, mensaje en una conversación o fin de otro workflow.",
        )
        .tags(&["evento", "hook", "event", "cuando termine", "al fallar", "encadenar", "arranque"])
        .params(
            json!({
                "event": {"enum": APP_EVENTS},
                "workflow": {"type": "string", "pattern": IDENT,
                    "description": "Solo para workflow_finished y workflow_failed: id del workflow observado."}
            }),
            &["event"],
        )
        .example(json!({"event": "workflow_failed", "workflow": "resumen_diario"})),
    );
    all.push(
        ComponentSpec::new(
            "trigger.poll",
            Trigger,
            "Sondeo con detección de cambio",
            "Mide algo cada cierto tiempo (por ejemplo cuántos correos sin leer hay) y sigue con el resto del workflow solo si el resultado cambió. Ideal para «avisame cuando llegue un correo nuevo» sin gastar al agente en cada medición.",
        )
        .tags(&[
            "sondeo", "poll", "polling", "cambio", "change", "detectar", "correo nuevo", "email",
            "mail", "novedad", "revisar cada", "avisar cuando", "contador", "monitorear", "watch",
        ])
        .params(
            json!({
                "every": duration("Cada cuánto medir, por ejemplo `10m`. Mínimo `1m`."),
                "probe": {"type": "string", "pattern": IDENT,
                    "description": "Id del nodo que mide. Es el primer nodo que corre en cada medición."},
                "detect": {
                    "type": "object",
                    "properties": {
                        "strategy": {"enum": ["changed", "unique", "greatest"],
                            "description": "changed: el valor es distinto al anterior; unique: aparece un id no visto (lo indicado para correos o elementos nuevos); greatest: un número o fecha supera al mayor visto."},
                        "key": expr("Expresión sobre la salida de la sonda, por ejemplo `nodes.contar.output.unread`."),
                        "prime_on_enable": {"type": "boolean", "default": true,
                            "description": "La primera medición al activar solo guarda el valor y no dispara."},
                        "for": duration("El cambio debe sostenerse este tiempo antes de disparar."),
                        "from": expr("Condición sobre el valor anterior (`trigger.previous`)."),
                        "to": expr("Condición sobre el valor nuevo (`trigger.value`)."),
                        "history": {"type": "integer", "minimum": 1, "maximum": 10000, "default": 1000,
                            "description": "Ids recordados con `unique`."}
                    },
                    "required": ["strategy", "key"],
                    "additionalProperties": false
                }
            }),
            &["every", "probe", "detect"],
        )
        .exprs(&["detect.key", "detect.from", "detect.to"])
        .example(json!({
            "every": "10m", "probe": "contar",
            "detect": {"strategy": "changed", "key": "nodes.contar.output.unread", "prime_on_enable": true}
        }))
        .core(),
    );
    all.push(
        ComponentSpec::new(
            "trigger.webhook",
            Trigger,
            "Webhook local",
            "Un POST a http://127.0.0.1:47821/w/<workflow>/<disparador> despierta el workflow. Pide la cabecera `x-boetos-token` con el token del workflow (se ve y se rota en la ventana de workflows; sin el token correcto no pasa nada). El cuerpo JSON se valida contra los `inputs` declarados y queda como entradas del run y como `trigger.body`. Solo escucha en loopback: ningún programa de otra máquina puede llegar.",
        )
        .tags(&[
            "webhook", "http", "post", "local", "loopback", "127.0.0.1", "externo", "incoming",
            "disparar", "cuando llega algo",
        ])
        .params(
            json!({"note": {"type": "string", "description": "Nota libre para quien lee la definición; el despacho no lo usa."}}),
            &[],
        )
        .example(json!({})),
    );
    all.push(
        ComponentSpec::new(
            "trigger.file_watch",
            Trigger,
            "Carpeta vigilada",
            "Vigia una carpeta (o un archivo) dentro de las rutas de `permissions.fs` y despierta el workflow cuando algo que coincide con el glob se crea, se modifica o se borra. Varios cambios seguidos se juntan en un solo disparo con `debounce_secs`. Al activar, la primera foto solo guarda el estado: no dispara por lo que ya estaba.",
        )
        .tags(&[
            "file watch", "carpeta", "vigilar", "watch", "archivo nuevo", "cuando se crea",
            "folder", "changes", "descargas", "organizar",
        ])
        .params(
            json!({
                "path": text("Ruta absoluta de la carpeta o archivo a vigilar; tiene que estar dentro de `permissions.fs`."),
                "glob": {"type": "string", "description": "Filtro opcional sobre la ruta relativa: `*.txt`, `sub/*.md` o `**/*.pdf`. Sin glob vale todo."},
                "events": {"type": "array", "items": {"enum": ["created", "modified", "deleted"]},
                    "description": "Qué cambios disparan. Por defecto, los tres."},
                "debounce_secs": {"type": "integer", "minimum": 0, "maximum": 60, "default": 2,
                    "description": "Segundos de quietud antes de disparar; junta los cambios seguidos en uno."}
            }),
            &["path"],
        )
        .example(json!({"path": "C:/Users/yo/Descargas", "glob": "*.pdf", "events": ["created"], "debounce_secs": 2})),
    );

    // --- Flujo --------------------------------------------------------------
    all.push(
        ComponentSpec::new(
            "flow.if",
            Flow,
            "Condicional (si / si no)",
            "Sigue por `true` o por `false` según una condición.",
        )
        .tags(&[
            "if",
            "si",
            "condicion",
            "condition",
            "sino",
            "else",
            "comparar",
            "decidir",
        ])
        .params(
            json!({"cond": expr("Expresión que da verdadero o falso.")}),
            &["cond"],
        )
        .exprs(&["cond"])
        .ports(&["true", "false"])
        .example(json!({"cond": "trigger.value > trigger.previous"}))
        .core(),
    );
    all.push(
        ComponentSpec::new(
            "flow.switch",
            Flow,
            "Switch (varios casos)",
            "Compara un valor con varios casos y sigue por el puerto del primero que coincide, o por `default`.",
        )
        .tags(&["switch", "caso", "case", "segun", "varias ramas", "elegir", "match"])
        .params(
            json!({
                "value": expr("Expresión cuyo valor se compara."),
                "cases": {
                    "type": "array", "minItems": 1, "maxItems": 20,
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "pattern": IDENT, "description": "Nombre del puerto de salida."},
                            "equals": {"description": "Valor JSON con el que se compara."}
                        },
                        "required": ["name", "equals"],
                        "additionalProperties": false
                    }
                }
            }),
            &["value", "cases"],
        )
        .exprs(&["value"])
        .example(json!({"value": "inputs.prioridad", "cases": [
            {"name": "alta", "equals": "alta"}, {"name": "baja", "equals": "baja"}]})),
    );
    all.push(
        ComponentSpec::new(
            "flow.for_each",
            Flow,
            "Para cada elemento (for each)",
            "Repite el cuerpo (puerto `each`) por cada elemento de una lista, con `loop.item` y `loop.index`. Al terminar sigue por `done` con `results`.",
        )
        .tags(&["for each", "foreach", "para cada", "repetir", "bucle", "loop", "lista", "iterar", "recorrer"])
        .params(
            json!({
                "items": expr("Expresión que da una lista."),
                "max_items": {"type": "integer", "minimum": 1, "maximum": 10000, "default": 1000,
                    "description": "Tope de elementos; si la lista es más larga el nodo falla."},
                "concurrency": {"type": "integer", "minimum": 1, "maximum": 10, "default": 1,
                    "description": "Iteraciones en paralelo."}
            }),
            &["items"],
        )
        .exprs(&["items"])
        .ports(&["each", "done"])
        .outputs(json!({"type": "object", "properties": {"results": {"type": "array"}}}))
        .example(json!({"items": "nodes.listar.output.files", "max_items": 100})),
    );
    all.push(
        ComponentSpec::new(
            "flow.while",
            Flow,
            "Mientras (while)",
            "Repite el cuerpo (puerto `body`) mientras la condición sea verdadera, con `loop.index`. Al terminar sigue por `done`. Si al llegar a `max_iterations` la condición sigue verdadera, el nodo falla: nunca queda un bucle sin fin.",
        )
        .tags(&["while", "mientras", "repetir hasta", "until", "bucle", "loop", "reintentar"])
        .params(
            json!({
                "cond": expr("Expresión que se evalúa antes de cada iteración."),
                "max_iterations": {"type": "integer", "minimum": 1, "maximum": 1000,
                    "description": "Obligatorio: nunca hay un bucle sin tope."}
            }),
            &["cond", "max_iterations"],
        )
        .exprs(&["cond"])
        .ports(&["body", "done"])
        .example(json!({"cond": "vars.intentos < 3", "max_iterations": 5})),
    );
    all.push(
        ComponentSpec::new(
            "flow.parallel",
            Flow,
            "En paralelo",
            "Lanza a la vez todas las ramas que salen del puerto `out`. Se vuelven a unir con `flow.join`.",
        )
        .tags(&["parallel", "paralelo", "a la vez", "simultaneo", "fan out", "ramas"])
        .params(
            json!({"max_concurrency": {"type": "integer", "minimum": 1, "maximum": 10, "default": 4}}),
            &[],
        )
        .example(json!({"max_concurrency": 2})),
    );
    all.push(
        ComponentSpec::new(
            "flow.join",
            Flow,
            "Unir ramas",
            "Espera a que lleguen todas las ramas que entran y sigue una sola vez.",
        )
        .tags(&[
            "join",
            "unir",
            "esperar ramas",
            "merge",
            "juntar",
            "sincronizar",
        ])
        .params(json!({"mode": {"enum": ["all"], "default": "all"}}), &[])
        .example(json!({"mode": "all"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.try",
            Flow,
            "Intentar y capturar (try / catch)",
            "Corre el cuerpo del puerto `try`. Si algo falla dentro, corre el cuerpo de `catch` con el error en `nodes.<id>.output.error`. Después sigue por `done` en ambos casos (`output.error` es null si no hubo fallo). Un `flow.stop` y una cancelación no se capturan.",
        )
        .tags(&["try", "catch", "error", "manejo de errores", "fallo", "excepcion", "capturar"])
        .ports(&["try", "catch", "done"])
        .outputs(json!({"type": "object", "properties": {"error": {"type": ["string", "null"]}}}))
        .example(json!({})),
    );
    all.push(
        ComponentSpec::new(
            "flow.wait",
            Flow,
            "Esperar",
            "Pausa el run una duración o hasta una fecha. La espera sobrevive a un reinicio de la app.",
        )
        .tags(&["wait", "esperar", "delay", "demora", "pausa", "sleep", "hasta"])
        .schema(json!({
            "type": "object",
            "properties": {
                "duration": duration("Cuánto esperar, por ejemplo `30s`."),
                "until": expr("Expresión que da una fecha y hora ISO 8601.")
            },
            "oneOf": [{"required": ["duration"]}, {"required": ["until"]}],
            "additionalProperties": false
        }))
        .exprs(&["until"])
        .example(json!({"duration": "30s"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.debounce",
            Flow,
            "Esperar quietud (debounce)",
            "Sigue solo cuando pasó `quiet` sin otro disparo: cada disparo nuevo cancela el run que estaba esperando. Exige `concurrency.mode` = `restart`, que también cancela un run que ya haya pasado de este nodo.",
        )
        .tags(&["debounce", "quietud", "rebote", "rafaga", "juntar disparos", "esperar que termine"])
        .params(json!({"quiet": duration("Cuánto tiempo sin otro disparo, por ejemplo `30s`.")}), &["quiet"])
        .example(json!({"quiet": "30s"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.throttle",
            Flow,
            "Limitar frecuencia (throttle)",
            "Deja pasar por `pass` como mucho una vez cada `every`; el resto sale por `blocked`. El último paso se guarda en el estado del workflow, así que vale entre runs y tras un reinicio. Con `key` cada valor tiene su propio límite.",
        )
        .tags(&["throttle", "limite", "frecuencia", "como mucho", "rate limit", "no repetir avisos", "cada tanto"])
        .ports(&["pass", "blocked"])
        .params(
            json!({"every": duration("Tiempo mínimo entre dos pasos, por ejemplo `1h`."),
                   "key": {"type": "string", "maxLength": 48, "description": "Opcional: separa el límite por valor; admite plantillas."}}),
            &["every"],
        )
        .risk(Risk::LocalWrite)
        .example(json!({"every": "1h"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.wait_for_event",
            Flow,
            "Esperar un evento",
            "Detiene el run hasta que ocurra un evento de la app (los de `trigger.hook`) y sale por `received`, o por `timeout` si no llega a tiempo. Solo cuentan los eventos posteriores a que el nodo empiece a esperar. La espera no sobrevive a un reinicio y cuenta para el plazo del run.",
        )
        .tags(&["esperar evento", "wait for event", "cuando termine", "hasta que", "sincronizar", "workflow_finished"])
        .ports(&["received", "timeout"])
        .params(
            json!({"event": {"enum": APP_EVENTS},
                   "workflow": {"type": "string", "description": "Solo para workflow_finished y workflow_failed: id del workflow observado."},
                   "timeout": duration("Cuánto esperar como máximo, por ejemplo `5m`.")}),
            &["event", "timeout"],
        )
        .outputs(json!({"type": "object", "properties": {
            "event": {"type": ["string", "null"]}, "source": {"type": ["string", "null"]}, "detail": {"type": "string"}}}))
        .example(json!({"event": "workflow_finished", "workflow": "resumen_diario", "timeout": "5m"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.stop",
            Flow,
            "Terminar",
            "Termina el run (o el cuerpo del sub-workflow) con éxito o error y un valor de salida.",
        )
        .tags(&[
            "stop", "terminar", "fin", "end", "return", "salir", "abortar", "cortar",
        ])
        .params(
            json!({
                "status": {"enum": ["success", "error"], "default": "success"},
                "message": text("Plantilla del mensaje final."),
                "output": {"description": "Valor devuelto; admite plantillas en sus textos."}
            }),
            &[],
        )
        .example(json!({"status": "error", "message": "Sin datos para {{ inputs.fecha }}"})),
    );
    all.push(
        ComponentSpec::new(
            "flow.sub_workflow",
            Flow,
            "Llamar a otro workflow",
            "Ejecuta otro workflow como un componente y espera su resultado en `nodes.<id>.output`. Profundidad máxima 5; no puede llamarse a sí mismo.",
        )
        .tags(&["sub workflow", "subworkflow", "llamar", "componente", "reutilizar", "workflow", "anidar", "modulo"])
        .params(
            json!({
                "workflow": {"type": "string", "pattern": IDENT, "description": "Id del workflow a llamar."},
                "inputs": {"type": "object", "description": "Valores de entrada; los textos admiten plantillas."}
            }),
            &["workflow"],
        )
        .example(json!({"workflow": "resumir_texto", "inputs": {"texto": "{{ nodes.leer.output.text }}"}})),
    );

    // --- Datos --------------------------------------------------------------
    all.push(
        ComponentSpec::new(
            "const",
            Data,
            "Constante",
            "Un valor fijo, disponible en `nodes.<id>.output`.",
        )
        .tags(&["constante", "const", "valor fijo", "literal", "dato"])
        .params(
            json!({"value": {"description": "Cualquier valor JSON."}}),
            &["value"],
        )
        .example(json!({"value": {"umbral": 5}})),
    );
    all.push(
        ComponentSpec::new(
            "param",
            Data,
            "Parámetro de entrada",
            "Lee un parámetro de los `inputs` del workflow, con valor por defecto si no vino.",
        )
        .tags(&["parametro", "param", "entrada", "input", "argumento"])
        .params(
            json!({"name": {"type": "string", "pattern": IDENT}, "default": {"description": "Valor si falta."}}),
            &["name"],
        )
        .example(json!({"name": "carpeta", "default": "Documentos"})),
    );
    all.push(
        ComponentSpec::new(
            "var.set",
            Data,
            "Definir variable",
            "Guarda un valor (o una transformación) en `vars.<name>` durante este run.",
        )
        .tags(&[
            "variable",
            "var",
            "asignar",
            "set",
            "transformar",
            "calcular",
            "guardar valor",
        ])
        .params(
            json!({"name": {"type": "string", "pattern": IDENT},
                   "value": {"description": "Valor; los textos con `{{ }}` se evalúan."}}),
            &["name", "value"],
        )
        .example(json!({"name": "total", "value": "{{ nodes.contar.output.n * 2 }}"})),
    );
    all.push(
        ComponentSpec::new(
            "var.get",
            Data,
            "Leer variable",
            "Lee `vars.<name>` y lo deja como salida del nodo.",
        )
        .tags(&["variable", "var", "leer", "get"])
        .params(
            json!({"name": {"type": "string", "pattern": IDENT}}),
            &["name"],
        )
        .example(json!({"name": "total"})),
    );
    all.push(
        ComponentSpec::new(
            "state.get",
            Data,
            "Leer estado persistente",
            "Lee un valor que el workflow guardó en runs anteriores (sobrevive al reinicio).",
        )
        .tags(&[
            "estado",
            "state",
            "persistente",
            "recordar",
            "ultimo valor",
            "memoria del workflow",
        ])
        .params(
            json!({"key": {"type": "string", "minLength": 1, "maxLength": 128}, "default": {}}),
            &["key"],
        )
        .example(json!({"key": "ultimo_total", "default": 0})),
    );
    all.push(
        ComponentSpec::new(
            "state.set",
            Data,
            "Guardar estado persistente",
            "Guarda un valor para los próximos runs de este workflow.",
        )
        .tags(&[
            "estado",
            "state",
            "persistente",
            "guardar",
            "recordar",
            "set",
        ])
        .params(
            json!({"key": {"type": "string", "minLength": 1, "maxLength": 128},
                   "value": {"description": "Valor; los textos con `{{ }}` se evalúan."}}),
            &["key", "value"],
        )
        .risk(Risk::LocalWrite)
        .example(json!({"key": "ultimo_total", "value": "{{ vars.total }}"})),
    );
    all.push(
        ComponentSpec::new(
            "data.dedupe",
            Data,
            "Descartar lo ya visto",
            "De una lista, deja en `output.new` los elementos que no aparecieron en runs anteriores y los recuerda (solo su huella) en el estado del workflow. Se marcan como vistos al pasar por este nodo, aunque después falle otro.",
        )
        .tags(&["dedupe", "duplicados", "repetidos", "nuevos", "ya visto", "sin repetir", "unicos"])
        .params(
            json!({"items": {"description": "La lista; por ejemplo `{{ nodes.leer.output.items }}`."},
                   "key": {"type": "string", "minLength": 1, "maxLength": 48, "description": "Nombre del recuerdo."},
                   "by": {"type": "string", "description": "Puntero JSON que identifica cada elemento (`/link`); sin él, el elemento entero."},
                   "keep": {"type": "integer", "minimum": 1, "maximum": 3000, "default": 1000, "description": "Cuántas huellas recordar."}}),
            &["items", "key"],
        )
        .outputs(json!({"type": "object", "properties": {"new": {"type": "array"}, "count": {"type": "integer"}}}))
        .risk(Risk::LocalWrite)
        .example(json!({"items": "{{ nodes.feed.output.items }}", "key": "noticias", "by": "/link"})),
    );
    all.push(
        ComponentSpec::new(
            "data.diff",
            Data,
            "Comparar dos valores",
            "Compara `before` y `after`. En listas da los elementos `added` y `removed` (y `changed` si se identifican con `by`); en objetos, las claves. `equal` dice si son iguales.",
        )
        .tags(&["diff", "comparar", "diferencias", "que cambio", "agregados", "borrados"])
        .params(
            json!({"before": {"description": "Valor anterior."}, "after": {"description": "Valor nuevo."},
                   "by": {"type": "string", "description": "Puntero JSON que identifica cada elemento de una lista (`/id`)."}}),
            &["before", "after"],
        )
        .outputs(json!({"type": "object", "properties": {
            "equal": {"type": "boolean"}, "added": {"type": "array"}, "removed": {"type": "array"}, "changed": {"type": "array"}}}))
        .example(json!({"before": "{{ nodes.antes.output }}", "after": "{{ nodes.ahora.output }}", "by": "/id"})),
    );
    all.push(
        ComponentSpec::new(
            "clipboard.read",
            Io,
            "Leer el portapapeles",
            "Deja en `output.text` el texto copiado (vacío si no hay texto). Es contenido no confiable y puede traer datos privados. Exige `permissions.clipboard.read`.",
        )
        .tags(&["portapapeles", "clipboard", "copiado", "pegar", "paste", "lo que copie"])
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}, "truncated": {"type": "boolean"}}}))
        .risk(Risk::LocalWrite)
        .needs(&[ClipboardRead])
        .example(json!({})),
    );
    all.push(
        ComponentSpec::new(
            "clipboard.write",
            Io,
            "Copiar al portapapeles",
            "Reemplaza lo que haya en el portapapeles por `text`. Exige `permissions.clipboard.write`.",
        )
        .tags(&["portapapeles", "clipboard", "copiar", "copy"])
        .params(json!({"text": text("Texto a copiar; admite plantillas.")}), &["text"])
        .risk(Risk::LocalWrite)
        .needs(&[ClipboardWrite])
        .example(json!({"text": "{{ nodes.resumir.output.text }}"})),
    );
    all.push(
        ComponentSpec::new(
            "url.open",
            Io,
            "Abrir una dirección web",
            "Abre una dirección `http(s)` en el navegador predeterminado. El dominio tiene que estar en `permissions.net`; lo que el navegador haga después (redirecciones) queda fuera del control del workflow.",
        )
        .tags(&["url", "abrir", "open", "navegador", "browser", "pagina", "link"])
        .params(json!({"url": text("Dirección completa; admite plantillas.")}), &["url"])
        .risk(Risk::External)
        .needs(&[Net])
        .example(json!({"url": "https://ejemplo.com/panel"})),
    );
    all.push(
        ComponentSpec::new(
            "app.open",
            Io,
            "Abrir una aplicación",
            "Abre una aplicación de `permissions.apps` sin argumentos ni consola. La ruta es fija en la definición: no puede venir de una expresión.",
        )
        .tags(&["app", "aplicacion", "abrir", "open", "lanzar", "ejecutable"])
        .params(json!({"app": {"type": "string", "minLength": 1, "description": "Ruta absoluta, igual a una de `permissions.apps`."}}), &["app"])
        .risk(Risk::External)
        .needs(&[Apps])
        .example(json!({"app": "C:/Windows/System32/notepad.exe"})),
    );
    all.push(
        ComponentSpec::new(
            "json.build",
            Data,
            "Armar objeto JSON",
            "Construye un objeto o lista a partir de una plantilla; los textos con `{{ }}` se evalúan.",
        )
        .tags(&["json", "objeto", "object", "armar", "construir", "build", "estructura"])
        .params(json!({"template": {"description": "Objeto o lista JSON."}}), &["template"])
        .example(json!({"template": {"titulo": "{{ inputs.titulo }}", "n": 3}})),
    );
    all.push(
        ComponentSpec::new(
            "json.parse",
            Data,
            "Leer JSON de un texto",
            "Convierte un texto JSON en un valor.",
        )
        .tags(&["json", "parse", "parsear", "texto a json", "leer json"])
        .params(
            json!({"text": text("Plantilla con el texto JSON.")}),
            &["text"],
        )
        .example(json!({"text": "{{ nodes.http.output.body }}"})),
    );
    all.push(
        ComponentSpec::new(
            "json.path",
            Data,
            "Extraer un campo (JSON Pointer)",
            "Toma una parte de un valor con un JSON Pointer (RFC 6901), por ejemplo `/items/0/nombre`.",
        )
        .tags(&["json", "path", "pointer", "campo", "extraer", "seleccionar", "propiedad"])
        .params(
            json!({"input": expr("Expresión con el valor de origen."),
                   "pointer": {"type": "string", "pattern": "^(/[^/]*)*$"},
                   "default": {"description": "Valor si el camino no existe."}}),
            &["input", "pointer"],
        )
        .exprs(&["input"])
        .example(json!({"input": "nodes.http.output.json", "pointer": "/items/0/nombre"})),
    );
    all.push(
        ComponentSpec::new(
            "json.merge",
            Data,
            "Combinar objetos",
            "Mezcla dos objetos; `patch` pisa a `base`.",
        )
        .tags(&[
            "json",
            "merge",
            "combinar",
            "mezclar",
            "unir objetos",
            "patch",
        ])
        .params(
            json!({"base": expr("Expresión con el objeto base."),
                       "patch": expr("Expresión con los cambios."),
                       "deep": {"type": "boolean", "default": true}}),
            &["base", "patch"],
        )
        .exprs(&["base", "patch"])
        .example(json!({"base": "vars.config", "patch": "inputs.cambios"})),
    );
    all.push(
        ComponentSpec::new(
            "json.validate",
            Data,
            "Validar con un esquema",
            "Comprueba un valor contra un JSON Schema; sigue por la salida con `valid` y la lista de errores.",
        )
        .tags(&["json", "validar", "schema", "esquema", "verificar", "validate"])
        .params(
            json!({"value": expr("Expresión con el valor a validar."), "schema": {"type": "object"}}),
            &["value", "schema"],
        )
        .exprs(&["value"])
        .outputs(json!({"type": "object", "properties": {
            "valid": {"type": "boolean"}, "errors": {"type": "array", "items": {"type": "string"}}}}))
        .example(json!({"value": "nodes.http.output.json", "schema": {"type": "object", "required": ["id"]}})),
    );
    all.push(
        ComponentSpec::new(
            "text.template",
            Data,
            "Plantilla de texto",
            "Arma un texto con `{{ }}` (Jinja).",
        )
        .tags(&[
            "texto",
            "plantilla",
            "template",
            "mensaje",
            "formatear",
            "concatenar",
            "jinja",
        ])
        .params(
            json!({"template": text("Texto con `{{ expresiones }}`.")}),
            &["template"],
        )
        .outputs(json!({"type": "string"}))
        .example(json!({"template": "Tenés {{ trigger.value }} correos sin leer"})),
    );
    all.push(
        ComponentSpec::new(
            "text.regex",
            Data,
            "Expresión regular",
            "Busca (`match`), extrae grupos (`extract`) o reemplaza (`replace`) en un texto.",
        )
        .tags(&["regex", "expresion regular", "buscar texto", "extraer", "reemplazar", "patron"])
        .params(
            json!({"input": text("Plantilla con el texto de origen."),
                   "pattern": {"type": "string", "minLength": 1},
                   "mode": {"enum": ["match", "extract", "replace"], "default": "match"},
                   "replacement": text("Solo con `replace`.")}),
            &["input", "pattern"],
        )
        .example(json!({"input": "{{ nodes.leer.output.text }}", "pattern": "\\d{4}-\\d{2}-\\d{2}", "mode": "extract"})),
    );
    all.push(
        ComponentSpec::new(
            "date.now",
            Data,
            "Fecha y hora actual",
            "Devuelve el momento actual en ISO 8601.",
        )
        .tags(&["fecha", "hora", "ahora", "now", "date", "time", "hoy"])
        .params(
            json!({"tz": {"enum": ["local", "utc"], "default": "local",
                "description": "Zona horaria: la del equipo o UTC."}}),
            &[],
        )
        .example(json!({}))
        .outputs(json!({"type": "string"})),
    );
    all.push(
        ComponentSpec::new("date.format", Data, "Formatear fecha", "Da formato a una fecha con un patrón strftime.")
            .tags(&["fecha", "formatear", "format", "date", "strftime"])
            .params(
                json!({"value": expr("Expresión con la fecha ISO 8601."), "format": {"type": "string", "minLength": 1}}),
                &["value", "format"],
            )
            .exprs(&["value"])
            .outputs(json!({"type": "string"}))
            .example(json!({"value": "nodes.ahora.output", "format": "%d/%m/%Y"})),
    );
    all.push(
        ComponentSpec::new(
            "date.add",
            Data,
            "Sumar o restar tiempo",
            "Suma a una fecha una duración (negativa para restar).",
        )
        .tags(&[
            "fecha", "sumar", "restar", "add", "date", "duracion", "ayer", "mañana",
        ])
        .params(
            json!({"value": expr("Expresión con la fecha ISO 8601."),
                       "amount": {"type": "string", "pattern": "^-?[0-9]+(ms|s|m|h|d)$"}}),
            &["value", "amount"],
        )
        .exprs(&["value"])
        .outputs(json!({"type": "string"}))
        .example(json!({"value": "nodes.ahora.output", "amount": "-1d"})),
    );

    // --- Entrada y salida ---------------------------------------------------
    all.push(
        ComponentSpec::new(
            "notify.toast",
            Io,
            "Aviso del sistema",
            "Muestra una notificación del sistema operativo, con título y texto.",
        )
        .tags(&[
            "notificar",
            "aviso",
            "notificacion",
            "toast",
            "alerta",
            "avisar",
            "notify",
            "alert",
            "recordatorio",
        ])
        .params(
            json!({"title": text("Plantilla del título."), "body": text("Plantilla del texto.")}),
            &["body"],
        )
        .risk(Risk::Notify)
        .example(json!({"title": "Correo", "body": "Tenés {{ trigger.value }} sin leer"}))
        .core(),
    );
    all.push(
        ComponentSpec::new(
            "tts.speak",
            Io,
            "Decir en voz alta",
            "Lee un texto con la voz configurada.",
        )
        .tags(&[
            "voz",
            "hablar",
            "decir",
            "speak",
            "tts",
            "leer en voz alta",
            "audio",
        ])
        .params(
            json!({"text": text("Plantilla del texto a decir.")}),
            &["text"],
        )
        .risk(Risk::Notify)
        .example(json!({"text": "Terminó el resumen"})),
    );
    all.push(
        ComponentSpec::new(
            "panel.show",
            Io,
            "Mostrar en el panel",
            "Deja un resultado como chat nuevo en el panel, con un aviso del sistema.",
        )
        .tags(&["panel", "chat", "mostrar", "resultado", "show", "entregar", "bandeja de entrada"])
        .params(
            json!({"title": text("Título del chat."), "body": text("Plantilla del contenido (Markdown).")}),
            &["body"],
        )
        .risk(Risk::Notify)
        .example(json!({"title": "Resumen del día", "body": "{{ nodes.resumir.output.text }}"})),
    );
    all.push(
        ComponentSpec::new(
            "log",
            Io,
            "Registrar",
            "Deja una línea en el historial del run. No va al archivo de registro de la app.",
        )
        .tags(&["log", "registrar", "depurar", "debug", "traza", "anotar"])
        .params(
            json!({"message": text("Plantilla del mensaje."),
                       "level": {"enum": ["info", "warn", "error"], "default": "info"}}),
            &["message"],
        )
        .example(json!({"message": "Procesé {{ vars.n }} elementos"})),
    );

    // --- IA -----------------------------------------------------------------
    all.push(
        ComponentSpec::new(
            "llm.call",
            Ai,
            "Consultar al modelo (LLM)",
            "Envía un prompt al modelo configurado y deja la respuesta en `nodes.<id>.output.text` (o un objeto, si pedís un esquema de salida). El contenido sale hacia el proveedor del modelo y la respuesta se trata como dato no confiable.",
        )
        .tags(&[
            "llm", "ia", "ai", "modelo", "prompt", "resumir", "summarize", "clasificar", "extraer",
            "traducir", "gpt", "claude", "gemini", "generar", "responder",
        ])
        .params(
            json!({
                "prompt": text("Plantilla del prompt."),
                "system": text("Plantilla de las instrucciones de sistema."),
                "model": {"type": "string", "format": "llm-model", "description": "Modelo; por defecto el configurado."},
                "max_tokens": {"type": "integer", "minimum": 1, "maximum": 100000},
                "output_schema": {"type": "object", "description": "JSON Schema de la respuesta; si está, la salida es un objeto validado."}
            }),
            &["prompt"],
        )
        .risk(Risk::External)
        .needs(&[Llm])
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}}}))
        .example(json!({"prompt": "Resumí en 3 líneas: {{ nodes.leer.output.text }}", "max_tokens": 400}))
        .core(),
    );

    // --- La persona -----------------------------------------------------------
    let human_tags = ["persona", "human", "esperar", "preguntar", "pausa"];
    let ask = |id: &str, title: &str, what: &str, extra: &[&str]| {
        ComponentSpec::new(
            id,
            Human,
            title,
            &format!(
                "{what} El run queda en espera (sobrevive a un reinicio) hasta que respondas en la ventana de workflows. El plazo es el `timeout` del nodo: 24 h por defecto, 7 días como mucho; al vencer sigue por el puerto `expired`."
            ),
        )
        .tags(&[&human_tags[..], extra].concat())
        .risk(Risk::Notify)
    };
    let heading = |mut extra: Value| {
        extra["title"] = text("Qué se pregunta, en una línea.");
        extra["message"] = text("Detalle o contexto para decidir.");
        extra
    };
    all.push(
        ask(
            "human.approve",
            "Pedir aprobación",
            "Pregunta sí o no y sigue por `approved` o `rejected`.",
            &["aprobar", "approve", "confirmar", "permiso"],
        )
        .params(heading(json!({})), &["title"])
        .ports(&["approved", "rejected", "expired"])
        .outputs(json!({"type": "object", "properties": {"approved": {"type": "boolean"}}}))
        .example(json!({"title": "¿Envío la respuesta?"})),
    );
    all.push(
        ask(
            "human.form",
            "Pedir datos",
            "Muestra un formulario hecho con `schema` (JSON Schema de un objeto) y deja lo completado en `output.values`.",
            &["formulario", "form", "completar", "datos"],
        )
        .params(
            heading(json!({"schema": {"type": "object", "description": "JSON Schema del formulario."}})),
            &["title", "schema"],
        )
        .ports(&["answered", "rejected", "expired"])
        .outputs(json!({"type": "object", "properties": {"values": {"type": "object"}}}))
        .example(json!({"title": "Datos del envío", "schema": {"type": "object", "properties": {"asunto": {"type": "string"}}}})),
    );
    all.push(
        ask(
            "human.choose",
            "Pedir que elija",
            "Ofrece las opciones de `options` y deja la elegida en `output.choice`.",
            &["elegir", "choose", "opciones"],
        )
        .params(
            heading(json!({"options": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 20}})),
            &["title", "options"],
        )
        .ports(&["answered", "rejected", "expired"])
        .outputs(json!({"type": "object", "properties": {"choice": {"type": "string"}}}))
        .example(json!({"title": "¿Con qué prioridad?", "options": ["alta", "normal"]})),
    );
    all.push(
        ask(
            "human.review_edit",
            "Revisar y corregir un texto",
            "Muestra `text` para que lo corrijas y deja el resultado en `output.text`.",
            &["revisar", "review", "editar", "borrador", "corregir"],
        )
        .params(
            heading(json!({"text": text("Texto a revisar.")})),
            &["title", "text"],
        )
        .ports(&["approved", "rejected", "expired"])
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}}}))
        .example(
            json!({"title": "Revisá el borrador", "text": "{{ nodes.redactar.output.text }}"}),
        ),
    );

    // --- Archivos -----------------------------------------------------------
    let path = || text("Ruta absoluta dentro de las carpetas de `permissions.fs`.");
    let file_tags = ["archivo", "file", "carpeta", "disco", "ruta"];
    let file = |id: &str,
                title: &str,
                what: &str,
                risk: Risk,
                props: Value,
                required: &[&str],
                example: Value,
                extra: &[&str]| {
        let mut tags: Vec<&str> = file_tags.to_vec();
        tags.extend_from_slice(extra);
        ComponentSpec::new(id, Io, title, what)
            .tags(&tags)
            .params(props, required)
            .risk(risk)
            .needs(&[Fs])
            .example(example)
    };
    all.push(file(
        "file.read",
        "Leer un archivo",
        "Lee un archivo de texto (hasta 1 MiB, UTF-8) y deja el contenido en `output.text`. Es dato no confiable.",
        Risk::Read,
        json!({"path": path()}),
        &["path"],
        json!({"path": "C:/Users/yo/Documents/notas.txt"}),
        &["leer", "read", "abrir", "contenido"],
    ));
    all.push(file(
        "file.write",
        "Escribir un archivo",
        "Crea o reemplaza un archivo de texto en una carpeta de `permissions.fs.write`.",
        Risk::LocalWrite,
        json!({"path": path(), "text": text("Plantilla del contenido.")}),
        &["path", "text"],
        json!({"path": "C:/Users/yo/Documents/resumen.txt", "text": "{{ nodes.resumir.output.text }}"}),
        &["escribir", "write", "guardar", "save", "crear"],
    ));
    all.push(file(
        "file.append",
        "Agregar a un archivo",
        "Agrega texto al final de un archivo (lo crea si no existe).",
        Risk::LocalWrite,
        json!({"path": path(), "text": text("Plantilla del texto a agregar.")}),
        &["path", "text"],
        json!({"path": "C:/Users/yo/Documents/registro.txt", "text": "{{ trigger.value }}\n"}),
        &["agregar", "append", "anexar", "registro", "log"],
    ));
    all.push(file(
        "file.list",
        "Listar una carpeta",
        "Devuelve las entradas de una carpeta (nombre, si es carpeta y tamaño), hasta 1000.",
        Risk::Read,
        json!({"path": path()}),
        &["path"],
        json!({"path": "C:/Users/yo/Descargas"}),
        &["listar", "list", "directorio", "contenido"],
    ));
    all.push(file(
        "file.exists",
        "Existe un archivo",
        "Devuelve `true` si la ruta existe.",
        Risk::Read,
        json!({"path": path()}),
        &["path"],
        json!({"path": "C:/Users/yo/Documents/notas.txt"}),
        &["existe", "exists", "comprobar"],
    ));
    all.push(file(
        "file.stat",
        "Datos de un archivo",
        "Devuelve tamaño, tipo y fecha de modificación (segundos Unix).",
        Risk::Read,
        json!({"path": path()}),
        &["path"],
        json!({"path": "C:/Users/yo/Documents/notas.txt"}),
        &["tamano", "size", "fecha", "modificado", "stat"],
    ));
    all.push(file(
        "file.copy",
        "Copiar un archivo",
        "Copia un archivo a otra ruta; no pisa el destino salvo con `overwrite`.",
        Risk::LocalWrite,
        json!({"from": path(), "to": path(), "overwrite": {"type": "boolean", "default": false}}),
        &["from", "to"],
        json!({"from": "C:/Users/yo/a.txt", "to": "C:/Users/yo/copia/a.txt"}),
        &["copiar", "copy", "duplicar"],
    ));
    all.push(file(
        "file.move",
        "Mover un archivo",
        "Mueve o renombra un archivo; ambas rutas deben estar en carpetas de escritura.",
        Risk::LocalWrite,
        json!({"from": path(), "to": path(), "overwrite": {"type": "boolean", "default": false}}),
        &["from", "to"],
        json!({"from": "C:/Users/yo/Descargas/a.pdf", "to": "C:/Users/yo/Documentos/a.pdf"}),
        &["mover", "move", "renombrar", "rename", "ordenar"],
    ));
    all.push(file(
        "file.delete",
        "Borrar un archivo",
        "Borra un archivo o una carpeta vacía. No se puede deshacer.",
        Risk::Destructive,
        json!({"path": path()}),
        &["path"],
        json!({"path": "C:/Users/yo/Descargas/viejo.tmp"}),
        &["borrar", "delete", "eliminar", "remove", "limpiar"],
    ));

    // --- Red ----------------------------------------------------------------
    all.push(
        ComponentSpec::new(
            "http.request",
            Integration,
            "Pedido HTTP",
            "Hace un pedido HTTP(S) a un dominio de `permissions.net`. No sigue redirecciones a otro dominio; la respuesta (hasta 1 MiB) es dato no confiable en `output.body` y `output.json`.",
        )
        .tags(&["http", "api", "web", "url", "get", "post", "webhook", "rest", "pedido", "request", "descargar"])
        .params(
            json!({
                "url": text("URL completa; el dominio debe estar en `permissions.net`."),
                "method": {"enum": ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"], "default": "GET"},
                "headers": {"type": "object", "description": "Cabeceras; los valores son texto."},
                "body": {"description": "Cuerpo: texto u objeto (se envía como JSON)."},
                "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 60, "default": 20},
                "max_bytes": {"type": "integer", "minimum": 1, "maximum": 1_048_576}
            }),
            &["url"],
        )
        .risk(Risk::External)
        .needs(&[Net])
        .outputs(json!({"type": "object", "properties": {"status": {"type": "integer"}, "ok": {"type": "boolean"}, "body": {"type": "string"}, "json": {}}}))
        .example(json!({"url": "https://api.ejemplo.com/estado", "method": "GET"})),
    );
    all.push(
        ComponentSpec::new(
            "rss.read",
            Integration,
            "Leer un feed RSS o Atom",
            "Descarga un feed de un dominio de `permissions.net` y devuelve sus entradas (título, enlace, id, fecha). Solo lee: sirve de sonda de un sondeo.",
        )
        .tags(&["rss", "atom", "feed", "noticias", "blog", "novedades", "news"])
        .params(
            json!({"url": text("URL del feed."), "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 20}}),
            &["url"],
        )
        .risk(Risk::Read)
        .needs(&[Net])
        .outputs(json!({"type": "object", "properties": {"items": {"type": "array"}, "count": {"type": "integer"}}}))
        .example(json!({"url": "https://blog.ejemplo.com/feed.xml", "limit": 10})),
    );

    // --- MCP ----------------------------------------------------------------
    let server = || text("Nombre o id del servidor MCP. Fijo: no admite expresiones.");
    all.push(
        ComponentSpec::new(
            "mcp.call",
            Integration,
            "Llamar a una herramienta MCP",
            "Llama a una herramienta de un servidor MCP. Servidor y herramienta son fijos y deben figurar como `servidor:herramienta` en `permissions.mcp`; la herramienta tiene que tener el permiso «siempre» de Ajustes › MCP. El resultado es dato no confiable.",
        )
        .tags(&["mcp", "herramienta", "tool", "servidor", "correo", "gmail", "calendario", "integracion"])
        .params(
            json!({
                "server": server(),
                "tool": text("Nombre de la herramienta. Fijo: no admite expresiones."),
                "arguments": {"type": "object", "description": "Argumentos de la herramienta; admiten plantillas."}
            }),
            &["server", "tool"],
        )
        .risk(Risk::External)
        .needs(&[Mcp])
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}, "json": {}}}))
        .example(json!({"server": "correo", "tool": "enviar", "arguments": {"para": "a@b.com", "texto": "{{ nodes.resumir.output.text }}"}})),
    );
    all.push(
        ComponentSpec::new(
            "mcp.read_resource",
            Integration,
            "Leer un recurso MCP",
            "Lee un recurso de un servidor MCP asignado al agente y deja su texto en `output.text` (contenido no confiable). Servidor y URI son fijos y van declarados en `permissions.mcp_resources`.",
        )
        .tags(&["mcp", "recurso", "resource", "resources", "documento", "leer recurso"])
        .params(
            json!({"server": {"type": "string", "minLength": 1, "description": "Id o nombre del servidor."},
                   "uri": {"type": "string", "minLength": 1, "maxLength": 2048, "description": "URI del recurso."}}),
            &["server", "uri"],
        )
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}, "is_error": {"type": "boolean"}}}))
        .risk(Risk::External)
        .needs(&[McpResources])
        .example(json!({"server": "notas", "uri": "file:///hoy.md"})),
    );
    all.push(
        ComponentSpec::new(
            "mcp.query",
            Integration,
            "Consultar con una herramienta MCP de solo lectura",
            "Como «Llamar a una herramienta MCP», pero solo acepta herramientas que el servidor declara de solo lectura. Por eso puede ser la sonda de un sondeo (por ejemplo, contar los correos sin leer).",
        )
        .tags(&["mcp", "consultar", "leer", "query", "correo", "no leidos", "contar", "sonda", "gmail"])
        .params(
            json!({
                "server": server(),
                "tool": text("Nombre de la herramienta. Fijo: no admite expresiones."),
                "arguments": {"type": "object", "description": "Argumentos de la herramienta."}
            }),
            &["server", "tool"],
        )
        .risk(Risk::Read)
        .needs(&[Mcp])
        .outputs(json!({"type": "object", "properties": {"text": {"type": "string"}, "json": {}}}))
        .example(json!({"server": "correo", "tool": "contar_no_leidos", "arguments": {}})),
    );
    all
}

use boetos_tasks::GatewayError;

/// Representaciones de un error MCP en los límites del anfitrión.
pub(crate) struct GatewayErrorText {
    /// Código estable del IPC del panel.
    pub(crate) code: &'static str,
    /// Explicación para el agente que pidió la llamada.
    pub(crate) agent: &'static str,
    /// Motivo en la traza de un paso que llama una herramienta.
    pub(crate) workflow_call: &'static str,
    /// Motivo en la traza de un paso que lee un recurso.
    pub(crate) workflow_resource: &'static str,
}

const SIGN_IN_AGAIN: &str =
    "venció la sesión del servidor MCP: pedile a Boetos en el chat que vuelva a iniciar sesión";
const RESOURCE_FAILED: &str = "el servidor MCP no pudo leer ese recurso";

/// Traduce el error del gateway al código y a los textos de cada interfaz.
/// No incorpora rutas, argumentos, datos del servidor ni detalles de almacenamiento.
pub(crate) fn gateway_error_text(error: &GatewayError) -> GatewayErrorText {
    match error {
        GatewayError::Denied => GatewayErrorText {
            code: "denied",
            agent: "La herramienta ya no está habilitada o asignada, o se revocó el permiso.",
            workflow_call: "la herramienta ya no está habilitada o se revocó el permiso",
            workflow_resource: "se revocó el acceso a ese servidor",
        },
        GatewayError::Declined => GatewayErrorText {
            code: "declined",
            agent: "La persona no aprobó la llamada.",
            workflow_call: "la llamada no fue aprobada",
            workflow_resource: RESOURCE_FAILED,
        },
        GatewayError::Cancelled => GatewayErrorText {
            code: "cancelled",
            agent: "La llamada se canceló.",
            workflow_call: "la llamada se canceló",
            workflow_resource: "la lectura se canceló",
        },
        GatewayError::SignIn => GatewayErrorText {
            code: "sign_in",
            agent: "Hay que iniciar sesión otra vez en este servidor: pedilo con sign_in_mcp_server.",
            workflow_call: SIGN_IN_AGAIN,
            workflow_resource: SIGN_IN_AGAIN,
        },
        GatewayError::Transport => GatewayErrorText {
            code: "transport",
            agent: "Falló la comunicación con el servidor MCP (¿está instalado, accesible y con sus claves cargadas? Si pide iniciar sesión, puede haber vencido: sign_in_mcp_server).",
            workflow_call: "falló la comunicación con el servidor MCP",
            workflow_resource: RESOURCE_FAILED,
        },
        GatewayError::Store(_) => GatewayErrorText {
            code: "storage",
            agent: "Error de almacenamiento.",
            workflow_call: "error de almacenamiento",
            workflow_resource: "la URI no es válida o falló el almacenamiento",
        },
    }
}

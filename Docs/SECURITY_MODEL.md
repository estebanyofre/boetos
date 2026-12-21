# Seguridad y privacidad

En el MVP, el host Rust media toda operación sensible. En la revisión, el modelo recibe únicamente el diff revisado por el usuario y devuelve texto estructurado; no dispone de herramientas, ejecución de comandos, acceso al repositorio ni escritura en disco, y su salida se valida en Rust antes de confirmarse ([Calidad](QUALITY_AND_EVALS.md)). En la conversación, el agente principal recibe además el historial, las skills aprobadas y los resultados de sus acciones; esas acciones no tocan archivos, red ni procesos, salvo las herramientas de terminal de la sección [Estado](#estado-de-la-integracion-de-agentes-externos).

| Riesgo | Control de diseño |
|---|---|
| Enviar contenido privado inadvertidamente | Mostrar proveedor, destino, selección y archivos excluidos antes de enviar; limitar tamaño e indicar omisiones y truncamiento. Si se cambia de local a cloud, confirmar de nuevo. La vista previa aplica a la revisión: conversación, subagentes y automatizaciones envían al proveedor de conversación sin vista previa, y el estado de un proyecto (git, archivos recientes, procesos) sale al proveedor como resultado de una acción. |
| Instrucciones en diffs, correos o documentos | Tratarlos como datos no confiables dentro de delimitadores. No pueden conceder permisos ni cambiar el destino. El golden set incluye casos de inyección. En la conversación, los resultados de acciones y de subagentes vuelven al modelo como mensaje de usuario, recortados y sin delimitadores; no otorgan permisos. |
| Respuesta que inventa o manipula referencias | El modelo cita IDs; Rust valida contra el manifiesto enviado y resuelve rutas. Una referencia no verificada nunca se confirma. |
| Contenido activo en la salida | Renderizar resultados como texto/markdown seguro, sin HTML ni scripts; no abrir enlaces automáticamente. Los enlaces a archivos los genera Rust. |
| Exposición de credenciales | Keychain/Credential Manager; nunca devolverlas al frontend ni incluirlas en prompts, logs, `params_json`, grabaciones de evaluación o exportaciones. |
| Confundir suscripción con facturación por API | Mostrar el modo de autenticación y consumo seleccionado. Usar el login oficial del agente para cuentas personales; evitar importar cookies o tokens de otras aplicaciones y cualquier fallback automático a API con costo. |
| IPC de escritorio demasiado amplio | Capacidades Tauri mínimas por ventana (el avatar solo accede a comandos de gesto, visibilidad, apertura del panel y registro de errores del frontend, no a comandos de tareas ni ajustes); el seguimiento global del cursor y del teclado existe solo durante un gesto iniciado sobre el avatar y únicamente detecta la suelta del botón y Escape, sin registrar ni transmitir otras entradas; validar comandos y parámetros en Rust; no cargar contenido remoto en ventanas con IPC. |
| API privada de macOS para transparencia | `macOSPrivateApi` se limita a lo necesario para la ventana transparente; se documenta la exclusión de la Mac App Store ([ADR-0001](adr/0001-shell-de-escritorio.md)). |
| Estado engañoso al cancelar | Distinguir solicitud, confirmación y pérdida de contacto. Explicar que cancelar no retira contenido ya enviado. |
| Historial sensible | Borrado y retención configurables; evitar copiar entradas completas en auditoría. Documentar cómo se protegen o eliminan exportaciones y copias. Las ejecuciones de agentes guardan objetivo, resultado y el texto de cada paso (acciones con sus argumentos incluidas): se eliminan con el agente y no tienen retención configurable. Un hook sobre `conversation_message` guarda un recorte del mensaje de la persona como objetivo de otra ejecución, y la cola de salida de un trabajo de terminal también queda en la base. |
| Casos de evaluación con datos reales | El golden set del repositorio solo contiene código propio o de licencia compatible. Exportar un caso del usuario es una acción explícita que muestra qué se copiará, se guarda localmente y no se envía a ningún servicio sin otra confirmación. |

## Workflows

El motor valida catálogo, esquemas y permisos antes de correr; un borrador solo admite pruebas en seco. `llm.call` requiere presupuesto en ambos workflows si se llama a través de un sub-workflow, y usa el proveedor configurado en el shell. Las credenciales no se entregan al motor. Las salidas del modelo se marcan como no confiables; en esta versión no hay nodos que las puedan convertir en rutas de archivos, URLs de destino o nombres de herramientas. Los sub-workflows se eligen por id literal.

En seco no se llama al proveedor, no se notifica ni se persiste `state.set`; se pueden fijar resultados para probar el grafo sin efectos. El historial almacena contenido de entradas y salidas, por lo que los parámetros e inputs de workflows no son un almacén de secretos. El shell excluye la credencial del proveedor de las respuestas destinadas al motor. El presupuesto de salida se solicita al proveedor y se contrasta con el consumo que informa (estimación por bytes cuando no lo informa).

Un intento con efectos se registra antes de delegar al host. Un reintento puede reutilizar salidas confirmadas solo con la misma versión e inputs; ante un efecto sin confirmar, el motor bloquea el reintento para evitar repetirlo.

## Antes de integrar acciones o agentes externos

- Una aprobación se vincula al agente, acción, recurso, destino y argumentos revisados. Especificar vigencia y uso; cualquier cambio relevante requiere reevaluación. El modelo no concede permisos.
- Ejecutar los agentes con permisos efectivos mínimos para archivos, red y secretos. Un proceso separado y un directorio de trabajo no constituyen aislamiento por sí solos. Si no puede comprobarse el alcance efectivo en una plataforma, no habilitar esa acción allí.
- Auditar decisión, alcance y resultado con datos redactados. Revocar permisos impide acciones futuras; verificar qué ocurre con ejecuciones ya iniciadas y con procesos descendientes.
- Para comunicaciones externas, empezar con lectura o borradores; mostrar destinatarios y contenido exacto antes de permitir un envío. Evitar reintentos automáticos de efectos externos si su resultado es desconocido.
- Cuando existan acciones con efectos, limitar el atajo de "límite de tiempo → `failed`" del MVP: el intento debe detener o confirmar el efecto antes de pasar a un estado terminal.

## Estado de la integración de agentes externos

Qué controles están aplicados hoy, para que la tabla anterior no se lea como si todo existiera:

| Integración | Aislamiento efectivo |
|---|---|
| Servidores MCP en ejecución autónoma | La ejecución autónoma no está habilitada. Existe un lanzador aislado para Windows (`McpStdio::isolated`: AppContainer sin capacidades dentro de un Job Object, [detalle](AGENT_PROTOCOL.md#panel-de-herramientas-mcp-y-skills)), pero ningún camino de la app lo usa todavía. |
| Servidores MCP desde el panel | Modo de confianza: corren con los permisos de la persona. Cada llamada se aprueba una sola vez, con un token que vence a los 90 segundos; la pasarela vuelve a verificar perfil, asignación y habilitación cada 100 ms y antes de entregar el resultado. Solo se termina el proceso directo. |
| Servidores MCP pedidos por el agente (TK #48 a #51) | Modo de confianza, pero nada se registra ni se llama sin la aprobación de la persona en una tarjeta del chat, aunque la autonomía esté activa: agregar o quitar un servidor, cambiar herramientas, cada llamada sin permiso «siempre» y los ajustes sensibles. La tarjeta muestra el comando exacto (o el dominio remoto) y su advertencia. «Siempre» queda atado al descriptor de la herramienta y se revoca en Ajustes. Los tokens y secretos van al almacén del SO y no pasan por el modelo, SQLite ni el registro. Un remoto exige https (o loopback), sin redirecciones y con respuesta acotada. El resultado de una herramienta vuelve al modelo marcado como contenido externo. El agente no puede tocar claves, su autonomía ni asignaciones. Sigue sin haber aislamiento del proceso local. |
| Herramientas de terminal (Codex, Claude Code, OpenCode) | Ninguno: corren con los permisos de la persona dentro de la carpeta de un proyecto registrado ([protocolo](AGENT_PROTOCOL.md#proyectos-y-trabajos-de-terminal)). |

Sobre las herramientas de terminal, los controles que sí existen son la lista cerrada de herramientas, la ausencia de intérprete de comandos, el pedido como argumento único, la aprobación de la persona cuando lo propone un agente, la cancelación del árbol de procesos y la cola de salida acotada. Falta el permiso mínimo y el aislamiento que exige la sección anterior: la carpeta de trabajo es fija, pero un directorio de trabajo no limita lo que el proceso puede alcanzar. Hasta contar con ese aislamiento, cada lanzamiento queda en decisión de la persona.

# Seguridad y privacidad

En el MVP, el host Rust media toda operación sensible. El modelo recibe únicamente el diff revisado por el usuario y devuelve texto estructurado; no dispone de herramientas, ejecución de comandos, acceso al repositorio ni escritura en disco. Su salida se valida en Rust antes de confirmarse ([Calidad](QUALITY_AND_EVALS.md)).

| Riesgo | Control de diseño |
|---|---|
| Enviar contenido privado inadvertidamente | Mostrar proveedor, destino, selección y archivos excluidos antes de enviar; limitar tamaño e indicar omisiones y truncamiento. Si se cambia de local a cloud, confirmar de nuevo. |
| Instrucciones en diffs, correos o documentos | Tratarlos como datos no confiables dentro de delimitadores. No pueden conceder permisos ni cambiar el destino. El golden set incluye casos de inyección. |
| Respuesta que inventa o manipula referencias | El modelo cita IDs; Rust valida contra el manifiesto enviado y resuelve rutas. Una referencia no verificada nunca se confirma. |
| Contenido activo en la salida | Renderizar resultados como texto/markdown seguro, sin HTML ni scripts; no abrir enlaces automáticamente. Los enlaces a archivos los genera Rust. |
| Exposición de credenciales | Keychain/Credential Manager; nunca devolverlas al frontend ni incluirlas en prompts, logs, `params_json`, grabaciones de evaluación o exportaciones. |
| Confundir suscripción con facturación por API | Mostrar el modo de autenticación y consumo seleccionado. Usar el login oficial del agente para cuentas personales; evitar importar cookies o tokens de otras aplicaciones y cualquier fallback automático a API con costo. |
| IPC de escritorio demasiado amplio | Capacidades Tauri mínimas por ventana (el avatar solo accede a comandos de gesto, visibilidad y apertura del panel, no a comandos de tareas ni ajustes); el seguimiento global del cursor y del teclado existe solo durante un gesto iniciado sobre el avatar y únicamente detecta la suelta del botón y Escape, sin registrar ni transmitir otras entradas; validar comandos y parámetros en Rust; no cargar contenido remoto en ventanas con IPC. |
| API privada de macOS para transparencia | `macOSPrivateApi` se limita a lo necesario para la ventana transparente; se documenta la exclusión de la Mac App Store ([ADR-0001](adr/0001-shell-de-escritorio.md)). |
| Estado engañoso al cancelar | Distinguir solicitud, confirmación y pérdida de contacto. Explicar que cancelar no retira contenido ya enviado. |
| Historial sensible | Borrado y retención configurables; evitar copiar entradas completas en auditoría. Documentar cómo se protegen o eliminan exportaciones y copias. |
| Casos de evaluación con datos reales | El golden set del repositorio solo contiene código propio o de licencia compatible. Exportar un caso del usuario es una acción explícita que muestra qué se copiará, se guarda localmente y no se envía a ningún servicio sin otra confirmación. |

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
| Servidores MCP en ejecución autónoma | `McpStdio::isolated`: AppContainer sin capacidades dentro de un Job Object ([detalle](AGENT_PROTOCOL.md#panel-de-herramientas-mcp-y-skills)). |
| Servidores MCP desde el panel | Modo de confianza: corren con los permisos de la persona tras su consentimiento explícito. |
| Herramientas de terminal (Codex, Claude Code, OpenCode) | Ninguno: corren con los permisos de la persona dentro de la carpeta de un proyecto registrado ([protocolo](AGENT_PROTOCOL.md#proyectos-y-trabajos-de-terminal)). |

Sobre las herramientas de terminal, los controles que sí existen son la lista cerrada de herramientas, la ausencia de intérprete de comandos, el pedido como argumento único, la aprobación de la persona cuando lo propone un agente, la cancelación del árbol de procesos y la cola de salida acotada. Falta el permiso mínimo y el aislamiento que exige la sección anterior: la carpeta de trabajo es fija, pero un directorio de trabajo no limita lo que el proceso puede alcanzar. Hasta contar con ese aislamiento, cada lanzamiento queda en decisión de la persona.

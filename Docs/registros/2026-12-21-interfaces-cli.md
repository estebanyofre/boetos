# Interfaces programáticas de Claude Code, Codex y OpenCode

> **Histórico.** Boetos dejó de lanzar estas herramientas (TK #93, 2026-12-22). Se conserva como registro; su recomendación ya no está vigente.

Investigación del TK #65. Probado el 2026-12-21 en **Windows 11**. **macOS: no verificado.** No se cambió código de producto ni se instaló nada.

## Resumen

- Las cuatro interfaces probadas cubren las cinco capacidades pedidas: primer pedido, segundo pedido en la misma sesión, permiso, cancelar y retomar.
- Ninguna necesita un shell ni una terminal: se lanza el ejecutable y se habla por stdin/stdout (`opencode serve --stdio` es la excepción: por stdout solo informa la URL de una API HTTP).
- Las conversaciones quedan en disco y se retoman desde un proceso nuevo, incluso después de matar el anterior. Lo que se pierde al morir el host es el turno en curso y el permiso pendiente (con Claude, cerrar solo stdin deja terminar el turno).
- Para Boetos, `herdr-core` no hace falta para retomar conversaciones. Ver [Recomendación](#recomendación-para-el-adr).

## Versiones

| Herramienta | Versión | Modelo usado |
|---|---|---|
| Claude Code (`claude`) | 2.1.354 | `haiku` (resolvió a `claude-haiku-5-5`) |
| Codex CLI (`codex app-server`, marcado `[experimental]` en la ayuda) | 0.179.0 | `gpt-6-luna`, esfuerzo bajo |
| OpenCode (`acp` y `serve --stdio`) | 2.6.6 (ACP protocolo 1) | `openai/gpt-6-luna` |

En el equipo hay además un OpenCode 2.4.6 más atrás en el `PATH`; no se probó.

## Método

Guiones Python descartables (fuera del repo) que lanzan cada ejecutable con `shell=False`, dentro de un *job object* de Windows para cerrar el árbol de procesos. Cada uno trabajó en una carpeta vacía. El host solo aprobó crear un archivo de texto concreto en esa carpeta y negó el resto. Las salidas crudas quedan fuera de Git, según la [política de evidencia](../LOCAL_GRAPHICAL_TESTING.md#política-de-evidencia).

## Capacidades

| Capacidad | `claude -p` stream-json | `codex app-server` | `opencode acp` | `opencode serve --stdio` |
|---|---|---|---|---|
| Enviar un pedido | Funciona | Funciona | Funciona | Funciona |
| Segundo pedido, misma sesión | Funciona | Funciona | Funciona | Funciona |
| Recibir y responder un permiso | Funciona, con una condición | Funciona, con una condición | Funciona | Funciona |
| Cancelar | Funciona | Funciona | Funciona | Funciona |
| Retomar en un proceso nuevo | Funciona | Funciona | Funciona | Funciona |
| Instrucción nueva con un turno en curso | Funciona (se encola) | Funciona (`turn/steer`) | No funciona (se rechaza) | Funciona (se acepta) |

### `claude -p --input-format stream-json --output-format stream-json`

Argumentos usados: `-p --input-format stream-json --output-format stream-json --verbose --model haiku --permission-prompts host --permission-prompt-tool stdio --permission-mode manual --setting-sources "" --strict-mcp-config --tools Write,PowerShell`.

- **Pedidos:** cada mensaje `{"type":"user",…}` por stdin produce un `result`. «Recordá MANGO» → `ok`; «¿qué palabra?» → `MANGO`, mismo `session_id`.
- **Permiso:** llega `control_request` con `subtype: can_use_tool` (herramienta, argumentos, sugerencias) y se contesta con `control_response` (`behavior: allow` o `deny`). Permitido: el archivo se creó. Negado: no se creó, el agente siguió el turno y el `result` informó `permission_denials: 1`.
- **Condición:** `--permission-prompts host` **solo no alcanza**. Sin `--permission-prompt-tool stdio` no llega ningún pedido: la escritura se niega sola («you haven't granted it yet»), con o sin el `control_request` `initialize` previo. El valor `stdio` no figura en la ayuda ni en la [referencia del CLI](https://code.claude.com/docs/en/cli-reference) (que documenta la bandera para herramientas MCP), así que puede cambiar sin aviso.
- **Cancelar:** `control_request` `interrupt` durante el texto → `[Request interrupted by user]` y `result` con `terminal_reason: aborted_streaming`; el mismo proceso aceptó el pedido siguiente. Con un permiso pendiente llega además `control_cancel_request` y el `result` dice `aborted_tools`; no se creó el archivo.
- **Retomar:** `--resume <id>` en un proceso nuevo, en la misma carpeta, respondió la palabra recordada. También después de matar el proceso con un permiso pendiente (el archivo no se creó). El id se puede fijar al empezar con `--session-id`. Retomar desde otra carpeta: no probado.
- **Instrucción en curso:** un segundo mensaje durante el turno se procesó después, como un turno aparte (dos `result`).

### `codex app-server`

JSON-RPC por líneas (sin el campo `jsonrpc`): `initialize`, `initialized`, `thread/start`, `turn/start`, hasta `turn/completed`. El esquema sale del propio binario (`codex app-server generate-json-schema`).

- **Pedidos:** dos turnos en el mismo hilo; recordó `MANGO`.
- **Permiso:** llega el pedido `item/commandExecution/requestApproval` (comando y carpeta) y se contesta `{"decision":"accept"}` o `"decline"`. Con `decline` el comando quedó `declined` y el turno siguió. `item/fileChange/requestApproval`: no probado (el modelo escribió con PowerShell).
- **Condición:** aprobar **no levanta el sandbox** en todos los casos:

  | `approvalPolicy` + `sandbox` | Resultado de `accept` |
  |---|---|
  | `untrusted` + `read-only` | El comando corrió y falló (`exitCode 1`); no se creó el archivo |
  | `untrusted` + `workspace-write` | Se creó |
  | `on-request` + `read-only` | Falló dentro del sandbox, pidió permiso y, aprobado, se creó |

- **Cancelar:** `turn/interrupt` → `turn/completed` con `status: interrupted`; el hilo siguió usable.
- **Retomar:** `thread/resume` en un proceso nuevo respondió la palabra recordada. Tras matar el proceso con un permiso pendiente, el último turno figuró `interrupted`, el archivo no se creó y el hilo siguió usable.
- **Instrucción en curso:** `turn/steer` durante el texto; la respuesta terminó con la palabra agregada.
- **Ojo:** carga los servidores MCP de la configuración personal (aparecieron unos veinte procesos hijos). Al cerrar stdin salió en 0,2 s y no quedó ninguno.

### `opencode acp`

JSON-RPC 2.0 por líneas: `initialize`, `session/new`, `session/set_config_option` (modelo), `session/prompt`.

- **Pedidos:** dos `session/prompt` en la misma sesión; recordó `MANGO`.
- **Permiso:** llega `session/request_permission` con la ruta, el diff y las opciones; con `allow_once` se creó el archivo, con `reject_once` no. Negar **termina el turno** (`stopReason: cancelled`).
- Los permisos se forzaron a `ask` con un `opencode.json` en la carpeta de prueba. Sin eso decide la configuración de la persona.
- **Cancelar:** `session/cancel` → `stopReason: cancelled`; la sesión siguió usable.
- **Retomar:** `session/resume` (sin repetir el historial) y `session/load` (lo reenvía como `session/update`), las dos en un proceso nuevo. Tras matar el proceso con un permiso pendiente, la herramienta quedó `failed`.
- **Instrucción en curso:** el segundo `session/prompt` devolvió `Session already has an active ACP prompt`. Hay que esperar o cancelar.
- Las capacidades anunciadas incluyen además `list`, `fork`, `delete` y `close` (no probadas).

### `opencode serve --stdio`

No habla un protocolo por stdin/stdout: imprime `{"url":"http://127.0.0.1:4096"}` y queda como API HTTP hasta que se cierra stdin. Exige autenticación básica (usuario `opencode`); se le pasó una contraseña descartable por la variable `OPENCODE_SERVER_PASSWORD` (también aceptó `OPENCODE_PASSWORD`). Rutas usadas, todas del propio `/openapi.json`:

- `POST /api/session` (con carpeta, modelo y reglas de permiso), `POST /api/session/{id}/prompt`, eventos por `GET /api/event` (SSE).
- **Permiso:** evento `permission.asked`; respuesta `POST …/permission/{requestID}/reply` con `once`, `always` o `reject`. Con `once` se creó; con `reject` no, y la ejecución quedó `interrupted`. El campo `message` del rechazo: no probado.
- **Cancelar:** `POST …/interrupt` → evento `session.execution.interrupted`.
- **Retomar:** un servidor nuevo respondió la palabra recordada. El permiso pendiente del proceso muerto **no sobrevive** (la lista quedó vacía). Mientras el servidor vive, el pedido pendiente se puede volver a consultar por REST (`GET …/permission`).
- La [referencia de la API](https://opencode.ai/docs/build/api) la declara experimental.

### Si el host se va (cerrar stdin en medio de un turno)

| Interfaz | Qué pasó |
|---|---|
| Claude | Terminó el turno y salió con código 0 |
| Codex | Salió en 0,2 s sin terminar el turno |
| OpenCode ACP | Salió enseguida sin terminar el turno |
| OpenCode serve | Salió en 1 s; el mensaje quedó guardado, cortado y con error `provider.transport` |

En los cuatro casos no quedaron procesos hijos unos segundos después.

## No probado

- macOS y Linux.
- Máquinas remotas (TK posterior).
- Imágenes, adjuntos, servidores MCP propios del host, preguntas al usuario, subagentes, compactación y vencimiento de sesión.
- `codex app-server daemon` / `proxy` / `--listen ws://`, `claude --bg` / `attach` y el servicio en segundo plano de OpenCode como procesos persistentes.
- Los adaptadores ACP de Claude y Codex (no se instaló nada) y `herdr-core` (tampoco).
- Concurrencia: varias sesiones a la vez.

Las pruebas dejaron sesiones descartables en el historial local de cada herramienta.

## Comparación con usar ACP para los tres

Lo de Claude y Codex sale **solo de documentación pública**; no se ejecutó.

| | Interfaces nativas | ACP para los tres |
|---|---|---|
| Qué hay que sumar | Nada: los tres binarios ya instalados | Dos adaptadores Node: [`claude-agent-acp`](https://github.com/agentclientprotocol/claude-agent-acp) (sobre el Claude Agent SDK) y [`codex-acp`](https://github.com/agentclientprotocol/codex-acp) (levanta `codex app-server`), ambos Apache-2.0. OpenCode lo trae |
| Código en Boetos | Tres clientes distintos | Un cliente, más las extensiones de cada adaptador |
| Permisos | Tres formas, con las condiciones de arriba | Una (`session/request_permission`) |
| Instrucción en curso | Claude encola, Codex `turn/steer` | No es parte común: en `codex-acp` es una extensión ([steering](https://github.com/agentclientprotocol/codex-acp/blob/main/docs/steering.md)); OpenCode lo rechaza |
| Fidelidad y atraso | La del proveedor | La que exponga el adaptador, con una capa más que actualizar |
| Cuenta de Claude | Binario oficial sin modificar | El adaptador usa el Agent SDK, con reglas de autenticación más estrictas (ver abajo) |

## Condiciones de cuenta y distribución (AUTH-01)

Leídas el 2026-12-21. No es asesoramiento legal.

### Anthropic

- [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance):
  - Ofrecer Claude Code dentro de un producto (preinstalado o **ejecutado** por él) requiere aceptar los [Commercial Terms](https://www.anthropic.com/legal/commercial-terms), no modificar el binario, no quitar ni restringir sus métodos de inicio de sesión, y no pagar, revender ni intermediar el uso: cada persona usa su credencial.
  - Un desarrollador **no puede** ofrecer inicio de sesión de Claude.ai en su app, rutear pedidos con credenciales Free/Pro/Max por cuenta de sus usuarios, ni recolectar o guardar esos tokens. Para productos y para el Agent SDK corresponde clave de API o un proveedor de nube.
  - No impide que una persona inicie sesión en el binario sin modificar con su propia suscripción.
  - El nombre se puede mencionar en texto («ejecuta Claude Code»); no usarlo en la marca ni el logo.
- [Agent SDK](https://code.claude.com/docs/en/agent-sdk/overview): salvo aprobación previa, un tercero no puede ofrecer el login ni los límites de claude.ai en sus productos, incluidos agentes hechos con el SDK.
- [Consumer Terms](https://www.anthropic.com/legal/consumer-terms): prohíben el acceso automatizado salvo con clave de API o donde Anthropic lo permita expresamente.

Por vía:

| Vía | Lectura |
|---|---|
| `claude -p` con la suscripción de la persona, binario instalado por ella | Encaja en la excepción del binario sin modificar. Como Boetos lo **ejecuta**, habría que aceptar los Commercial Terms antes de distribuirlo. **Confirmar con Anthropic**: el protocolo stream-json es el que usa el Agent SDK, cuya regla es más estricta |
| `claude -p` con clave de API de la persona | Vía sin ambigüedad |
| ACP con `claude-agent-acp` | Es un producto sobre el Agent SDK: asumir clave de API salvo aprobación |

### OpenAI

- [Terms of Use](https://openai.com/policies/terms-of-use/) (vigentes desde 2026-01-01, cuentas individuales): no compartir credenciales ni la cuenta; no extraer datos o salidas en forma automática o programática; no esquivar límites.
- [Autenticación](https://learn.chatgpt.com/docs/auth): Codex admite ChatGPT (suscripción) o clave de API, y recomienda la clave para flujos programáticos como CI.
- [app-server](https://learn.chatgpt.com/docs/app-server): está documentado para integrarlo en productos propios. Hay que identificarse con `clientInfo.name`; las integraciones pensadas para empresas deben pedir a OpenAI que las registre.
- [Sign in with ChatGPT, uso del plan](https://developers.openai.com/siwc/token-sharing-open-source): vía oficial para apps **de código abierto y alojadas localmente**; la app registra su propio cliente OAuth y puede configurar [app-server con ese token](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server). Está en vista previa y [con límites](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations). Una app paga o alojada en remoto tiene que pedir acceso. No probada en esta investigación; el TK #25 la implementa sin `app-server` ([ADR-0010](../adr/0010-cuenta-de-chatgpt.md)).
- El [código de Codex](https://github.com/openai/codex/blob/main/LICENSE) es Apache-2.0; la licencia no cambia las condiciones del servicio.

| Vía | Lectura |
|---|---|
| `app-server` con la sesión que la persona ya inició en Codex | Uso documentado de la interfaz; Boetos no toca credenciales. Para distribuir, conviene confirmar el caso |
| `app-server` con Sign in with ChatGPT | La vía prevista para apps de código abierto locales |
| `app-server` con clave de API | La recomendada para automatizar |
| ACP con `codex-acp` | Mismas condiciones que `app-server` |

### OpenCode

- El software es [MIT](https://github.com/anomalyco/opencode/blob/dev/LICENSE).
- Las [Terms of Use](https://opencode.ai/legal/terms-of-service) (vigentes desde 2026-11-25) cubren el sitio y los servicios alojados; prohíben, entre otras cosas, revender o ceder cuentas y claves de esos servicios.
- Con modelos de terceros rigen además las condiciones de ese proveedor. Usar a través de OpenCode una suscripción de Claude no esquiva las reglas de Anthropic de arriba.

## Recomendación para el ADR

1. **Un puerto propio en Boetos** (enviar, permiso, cancelar, retomar, eventos) con **un adaptador nativo por herramienta**: `claude -p` stream-json, `codex app-server` y `opencode acp`. Así no se suman dependencias Node ni se hereda el régimen del Agent SDK.
2. **OpenCode por ACP**, no por HTTP: cubre lo pedido sin puerto ni contraseña. Pasar a `serve` si hace falta mandar instrucciones con el turno en curso o recuperar permisos pendientes tras reconectar. Si más adelante se suman otros agentes, el cliente ACP ya queda hecho.
3. **El puerto no promete «instrucción en curso»** como capacidad común: que cada adaptador la declare.
4. **Permisos:** fijar en cada arranque el modo y el sandbox; no confiar en la configuración personal. Fijar la versión mínima de cada CLI y probar el protocolo al actualizar, sobre todo `--permission-prompt-tool stdio` (no documentado), `app-server` (experimental) y la API de OpenCode (experimental).
5. **Procesos:** meter cada agente en un *job object* y cerrarlo por stdin, con matar el árbol como respaldo.
6. **Persistencia:** guardar en SQLite herramienta, id de sesión y carpeta; al volver, retomar con el id y marcar interrumpido lo que estaba en curso. **`herdr-core` no hace falta para esto.**
7. **Si el requisito es que el trabajo siga con Boetos cerrado**, es otra decisión. Según su [README](https://github.com/herdrdev/herdr-core) (Apache-2.0, Windows x86_64; **no instalado ni probado**), `herdr-core` mantiene vivos programas en **terminales** que se pueden volver a abrir. Los protocolos de acá son JSON por tuberías, no terminales, y en Windows la consola puede alterar ese flujo (hipótesis, sin probar); además suma un servicio con actualizaciones propias. Antes conviene evaluar un proceso supervisor propio que retenga las tuberías, o los modos persistentes de cada herramienta.
8. **AUTH-01 antes de distribuir:** consultar a Anthropic el caso de la suscripción y decidir si OpenAI va por la sesión de Codex, Sign in with ChatGPT o clave de API.

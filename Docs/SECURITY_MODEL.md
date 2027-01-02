# Seguridad y privacidad

En el MVP, el host Rust media toda operación sensible. En la revisión, el modelo recibe únicamente el diff revisado por el usuario y devuelve texto estructurado; no dispone de herramientas, ejecución de comandos, acceso al repositorio ni escritura en disco, y su salida se valida en Rust antes de confirmarse ([Calidad](QUALITY_AND_EVALS.md)). En la conversación, el agente principal recibe además el historial, las skills aprobadas y los resultados de sus acciones; sus efectos sobre archivos, red o procesos pasan por acciones de chat, servidores MCP y workflows ([estado de cada integración](#estado-de-las-integraciones)).

| Riesgo | Control de diseño |
|---|---|
| Enviar contenido privado inadvertidamente | Mostrar proveedor, destino, selección y archivos excluidos antes de enviar; limitar tamaño e indicar omisiones y truncamiento. Si se cambia de local a cloud, confirmar de nuevo. La vista previa aplica a la revisión: conversación, subagentes y automatizaciones envían al proveedor de conversación sin vista previa, y el estado de un proyecto (git y archivos recientes) sale al proveedor como resultado de una acción. |
| Instrucciones en diffs, correos o documentos | Tratarlos como datos no confiables dentro de delimitadores. No pueden conceder permisos ni cambiar el destino. El golden set incluye casos de inyección. En la conversación, los resultados de acciones y de subagentes vuelven al modelo como mensaje de usuario, recortados y sin delimitadores; no otorgan permisos. |
| Respuesta que inventa o manipula referencias | El modelo cita IDs; Rust valida contra el manifiesto enviado y resuelve rutas. Una referencia no verificada nunca se confirma. |
| Contenido activo en la salida | Renderizar resultados como texto/markdown seguro, sin HTML ni scripts; no abrir enlaces automáticamente. Los enlaces a archivos los genera Rust. El chat usa `marked` solo como lexer y pinta los tokens como nodos de Svelte (sin `{@html}`); enlaces e imágenes se muestran como texto con su destino. Los diagramas Mermaid se generan con nivel `stricter` y se muestran como SVG dentro de `<img>`, que no ejecuta scripts ni pide recursos. |
| Tema de terceros que tapa la interfaz | El SVG se rechaza si trae `<style>`, etiquetas HTML, scripts, eventos o referencias externas; al montarlo se quitan `style` y `class` de la raíz y el dibujo se recorta a su marco, así no puede ocultar avisos ni recibir clics fuera de él ([contrato](ANIMATION_CATALOG.md#charactersvg)). |
| Exposición de credenciales | Keychain/Credential Manager; nunca devolverlas al frontend ni incluirlas en prompts, logs, `params_json`, grabaciones de evaluación o exportaciones. Ningún comando lee una clave guardada: la interfaz solo sabe si existe y permite reemplazarla o borrarla. El token del webhook se muestra una vez, al generarlo. Todo lo que responde un servidor MCP (resultados, errores, descripciones de herramientas e indicaciones) pasa por un filtro que tacha los valores literales de sus claves y del token de acceso vigente ([alcance y límites](adr/0014-claves-atadas-a-su-destino.md#consecuencias)). |
| Credencial enviada a otro destino | Una clave por familia, atada al esquema, host y puerto para los que se guardó: con otra dirección no se envía, la cambie quien la cambie. Los clientes HTTP no siguen redirecciones y las claves de voz solo van a la dirección oficial. La sesión de ChatGPT solo se envía a `api.openai.com` y el ID token se verifica antes de guardarla. El agente no puede iniciarla ni cerrarla. Sus tokens viven solo en el almacén del SO. |
| Confundir suscripción con facturación por API | Mostrar el modo de autenticación y consumo seleccionado. Usar el login oficial del agente para cuentas personales; evitar importar cookies o tokens de otras aplicaciones y cualquier fallback automático a API con costo. |
| IPC de escritorio demasiado amplio | Capacidades Tauri mínimas por ventana (el avatar solo accede a gesto, menú, tema, aviso de workflow en espera y registro de errores del frontend, no a comandos de tareas ni ajustes); el seguimiento global del cursor y del teclado existe solo durante un gesto iniciado sobre el avatar y únicamente detecta la suelta del botón y Escape, sin registrar ni transmitir otras entradas; validar comandos y parámetros en Rust; no cargar contenido remoto en ventanas con IPC. |
| API privada de macOS para transparencia | `macOSPrivateApi` se limita a lo necesario para la ventana transparente; se documenta la exclusión de la Mac App Store ([ADR-0001](adr/0001-shell-de-escritorio.md)). |
| Estado engañoso al cancelar | Distinguir solicitud, confirmación y pérdida de contacto. Explicar que cancelar no retira contenido ya enviado. |
| Historial sensible | Borrado y retención configurables; evitar copiar entradas completas en auditoría. Las [exportaciones del chat](#búsqueda-y-exportación-de-chats) se guardan fuera de Boetos. Las ejecuciones de agentes guardan objetivo, resultado y el texto de cada paso (acciones con sus argumentos incluidas): se eliminan con el agente o al vencer la retención que la persona elija en Ajustes › General (de fábrica se conserva todo; el agente no puede cambiarla). La purga corre al abrir la app y una vez por día, y borra tareas, ejecuciones, llamadas MCP y ejecuciones de workflows terminadas; no toca mensajes, memorias ni la actividad de chats fijados. SQLite reutiliza el espacio liberado, pero no sobrescribe los datos borrados. Un hook sobre `conversation_message` guarda un recorte del mensaje de la persona como objetivo de otra ejecución. |
| Casos de evaluación con datos reales | El golden set del repositorio solo contiene código propio o de licencia compatible. Exportar un caso del usuario es una acción explícita que muestra qué se copiará, se guarda localmente y no se envía a ningún servicio sin otra confirmación. |

## Qué puede tocar un agente

Un agente no tiene terminal, sistema de archivos ni red propios, salvo en un chat de proyecto. Todo efecto pasa por una de estas vías:

| Vía | Alcance real |
|---|---|
| Acciones de Boetos ([protocolo](AGENT_PROTOCOL.md#protocolo-de-acciones)) | Lista cerrada: memoria, avisos, otros agentes, automatizaciones, ajustes y lectura de proyectos. |
| Chat de proyecto ([ADR-0019](adr/0019-chats-de-proyecto.md)) | Archivos: solo dentro de la carpeta. **Comandos: todo lo que puede hacer la persona**; el único freno es el nivel del chat (escribir y ejecutar piden permiso en Manual y Semiautomático). |
| Servidor MCP local | **Aislado** (predeterminado en Windows): solo ve su carpeta propia, su propio archivo, los programas que lo ejecutan y las carpetas que la persona permitió; internet solo si lo permite, y nunca `localhost` ([ADR-0016](adr/0016-aislamiento-de-servidores-mcp-locales.md)). **De confianza:** un programa que corre con los permisos de la persona: puede leer y modificar sus archivos y usar la red, más allá de lo que declaren sus herramientas. Boetos controla qué herramienta se llama, no qué hace el programa. |
| Servidor MCP remoto | Lo que haga el servicio con los argumentos recibidos y la sesión iniciada. |
| Workflow | Lo declarado en sus permisos, que el motor aplica ([Workflows](#workflows)). Sus herramientas MCP tienen el mismo alcance que en las filas anteriores. |

Asignar un servidor, habilitar una herramienta o exigir aprobación reduce **cuándo** se usa; el aislamiento reduce **qué puede tocar** el proceso mientras corre. En modo de confianza nada encierra al proceso: el alta muestra el comando exacto y advierte que corre con los permisos de la persona, así que conviene instalar solo servidores de confianza. Quedan en ese modo los servidores guardados antes del aislamiento, los de macOS y los que la persona pase a mano. Cómo funciona y sus límites: [Protocolo de agentes](AGENT_PROTOCOL.md#aislamiento-de-servidores-mcp).

## Aprobaciones

Esta es la única tabla de aprobaciones; los demás documentos enlazan acá. La regla es `boetos_tasks::approval_for` y su porqué está en [ADR-0013](adr/0013-niveles-de-aprobacion.md).

| Qué hace la acción | Manual | Semiautomático (de fábrica) | Automático |
|---|---|---|---|
| Nada sobre datos ni servicios (buscar un componente, cargar acciones, preguntarle a la persona) | Libre | Libre | Libre |
| Leer (memoria, proyectos, ajustes, búsqueda/lectura web, herramienta MCP declarada de solo lectura) | Pregunta cada vez | Libre | Libre |
| Cambiar, avisar o gastar | Pregunta cada vez | Pregunta: esta vez, siempre o rechazar | Libre |
| Enviar o invitar a terceros con una herramienta MCP ([ADR-0017](adr/0017-conectores-por-mcp-y-envio-con-aprobacion.md); se reconoce por el nombre) | Pregunta cada vez | Pregunta cada vez, sin «siempre» | **Pregunta cada vez, sin «siempre»**; un workflow no puede |
| Agregar, quitar o cambiar servidores y herramientas MCP; cambiar la dirección del proveedor | Pregunta cada vez | Pregunta cada vez, sin «siempre» | Libre |
| Proponer un workflow | Tarjeta con resumen y permisos | Tarjeta, sin «siempre» | Se activa solo |
| Usar una skill publicada por un servidor MCP | Pregunta cada vez | Una vez, y de nuevo si cambia | Libre |
| Escribir una clave o iniciar sesión | Siempre la persona | Siempre la persona | Siempre la persona |
| Cambiar su nivel, sus permisos «siempre», la retención o los perfiles | El agente no puede | El agente no puede | El agente no puede |

- El nivel es de cada chat y de cada automatización, y se lee antes de cada acción. Si no se puede leer, rige Manual. Los [topes](AGENT_PROTOCOL.md#topes) rigen en los tres.
- Un subagente usa el nivel del chat del que salió. Ni él ni una automatización esperan: dejan la tarjeta en un chat y siguen con lo que no dependa de ella.
- **Sin la persona delante, Automático no alcanza** para cambiar un ajuste, tocar servidores o herramientas MCP, usar una skill de un servidor o proponer un workflow: queda una tarjeta igual ([ADR-0015](adr/0015-cambios-sin-la-persona-delante.md)).
- **Una tarjeta solo se arma en el anfitrión y solo se decide desde su chat** (TK #185). Los bloques reservados (`boetos-proposal`, `-questions`, `-answers`, `-change`, `-resolution`) que llegan en texto ajeno (respuesta en vivo o guardada, notas de acciones, `new_chat`, `panel.show`, resultados de tareas) se desarman y se ven como texto. Cada propuesta pendiente recuerda el chat donde se mostró y el host rechaza decidirla desde otro, venga del panel o del celular.
- Las tarjetas vencen a las 24 horas o al cerrar la app. «Siempre» se revoca en Ajustes y deja de valer si cambia la herramienta, el workflow o el manifiesto.
- **Navegador controlado** ([ADR-0041](adr/0041-navegador-controlado-y-claves.md)): perfil propio y sin puertos; clave atada al origen exacto, escrita por la persona, nunca hacia el modelo; usarla pide permiso siempre.
- **Contactos** ([ADR-0040](adr/0040-contactos-entre-personas.md)): protocolo, llave y permisos aparte del teléfono; sin permisos de fábrica; envíos siempre a la vista; lo recibido no llega al modelo; tope por hora.
- **Observación** ([ADR-0039](adr/0039-descubrir-que-automatizar.md)): apagada de fábrica, cifrada, 7 días, con exclusiones; sin modelo ni acceso del agente; nada sale sin que la persona lo envíe.
- **Usar la PC** ([ADR-0038](adr/0038-usar-la-pc.md)): apagado de fábrica, por programa, con exclusiones que la persona no puede quitar, sin contraseñas, solo delante de la PC, y el texto leído endurece las demás escrituras.
- **Componentes en el chat** ([ADR-0035](adr/0035-componentes-declarativos-en-el-chat.md)): datos validados con topes que dibuja Boetos; sin HTML ni red. Van rotulados como contenido del agente y sus botones solo dejan un mensaje escrito.
- **Lecciones de chats** ([ADR-0034](adr/0034-lecciones-de-los-chats.md)): texto del modelo que queda en conversaciones futuras. Sale solo de lo que escribió la persona, sin herramientas, nunca de chats con contenido externo, con filtro de datos sensibles, limitado a un proyecto o agente, pendiente de aprobación y reversible.
- **Resumen de la mañana** ([ADR-0033](adr/0033-resumen-de-la-manana.md)): apagado de fábrica; consulta al modelo sin herramientas, así que el texto de un chat o un recordatorio no puede provocar acciones. Manda extractos y nombres de archivos al proveedor del chat y deja fuera los chats excluidos de la memoria.
- **Revisor de riesgos en Automático** ([ADR-0031](adr/0031-revisor-de-riesgos.md)): antes de una acción con efectos corren reglas fijas (borrados masivos, permisos, envíos fuera, comandos ocultos, archivos que luego se ejecutan y direcciones traídas de contenido externo) y, para lo dudoso, un modelo sin herramientas que no ve lo leído de afuera. Lo frenado pide permiso como en Manual; si el modelo falla o tarda, se pregunta; al tercer freno seguido el chat vuelve a Semiautomático. Solo endurece.
- **Riesgo que queda en Automático:** el revisor puede equivocarse y un texto ajeno puede provocar un efecto que ninguna regla reconozca. No revisa los pasos internos de un workflow ya aceptado. No es el nivel de fábrica y el selector lo advierte.
- «Solo lectura» lo declara el servidor MCP; Boetos no puede comprobarlo.

### Deshacer en la carpeta de un proyecto

Antes de escribir, editar o ejecutar en un chat de proyecto se copia en `<datos>\undo\` lo que se
puede tocar; si no se puede, no se actúa ([ADR-0027](adr/0027-deshacer-cambios-del-agente-en-archivos.md)).
Deshacer y rehacer son solo del panel: ni el agente ni el teléfono. No sale de la carpeta, no sigue
enlaces ni junctions, no toca `.git` y no pisa sin confirmar lo que la persona cambió después. Las
copias son contenido de los proyectos sin cifrar, con tope de 1 GB y 30 días, y se borran con el chat.
**No deshace** lo que un comando haga fuera de la carpeta (red, bases de datos, otros directorios) ni
en carpetas generadas.

## Imágenes adjuntas

Lo que la persona adjunta se envía al proveedor del chat. Se guarda sin metadatos (ni ubicación) en
`<datos>\images\`, sin cifrar, se borra con el chat o al vencer la retención y no entra al registro.
Solo se reenvían las del último mensaje, marcadas como contenido externo
([ADR-0028](adr/0028-imagenes-en-el-chat.md)). Una imagen puede mostrar datos privados: mirala antes de enviarla.

## Workflows

El motor valida catálogo, esquemas y permisos antes de correr; un borrador solo admite pruebas en seco. `llm.call` requiere presupuesto en ambos workflows si se llama a través de un sub-workflow, y usa el proveedor configurado en el shell. Las credenciales no se entregan al motor. Lo que viene del modelo, la red, MCP, un archivo, el portapapeles, un evento o el cuerpo de un webhook es **no confiable**: el validador sigue esas referencias (también a través de variables, estado, bucles y sub-workflows) y rechaza que lleguen a una ruta de `file.*` o a una URL de `http.request`, `rss.read` o `url.open`. Se admite un campo `enum` del `output_schema` de `llm.call` o la salida de una pausa `human.*`. Servidor, herramienta, URI, aplicación y sub-workflow son literales. La entrada de cada paso se guarda en la traza sin los secretos reconocibles por nombre (`Authorization`, `token`, `password`, parámetros de la URL…); las salidas y la definición no se redactan.

En seco no se llama al proveedor, no se notifica ni se persiste `state.set`; se pueden fijar resultados para probar el grafo sin efectos. El historial almacena contenido de entradas y salidas, por lo que los parámetros e inputs de workflows no son un almacén de secretos. El shell excluye la credencial del proveedor de las respuestas destinadas al motor. El presupuesto de salida se solicita al proveedor y se contrasta con el consumo que informa (estimación por bytes cuando no lo informa).

Un intento con efectos se registra antes de delegar al host. Un reintento puede reutilizar salidas confirmadas solo con la misma versión e inputs; ante un efecto sin confirmar, el motor bloquea el reintento para evitar repetirlo.

**Workflows propuestos por el agente (TK #56).** Cualquier agente puede buscar componentes, validar y proponer; ensayar, correr y pausar piden un chat con la persona, y un paso de un workflow no puede nada de esto. Si el nivel exige aprobación ([tabla](#aprobaciones)), la tarjeta muestra un resumen generado desde la definición (disparadores, lecturas, escrituras, envíos, riesgo, costo y permisos declarados) y nunca redactado por el modelo. Ensayar una definición no guardada la deja como borrador del agente (sin aprobar ni activar). El texto del modelo nunca aprueba: la decisión llega por `proposal_resolve` desde el panel.

**Archivos, red y MCP en workflows (TK #59).** Las rutas de `file.*` se canonicalizan antes de compararlas con `permissions.fs` (sin `..`, sin enlaces que escapen; leer vale en carpetas de lectura o escritura, escribir solo en las de escritura; tope de 1 MiB; `file.delete` es destructivo y no borra carpetas con contenido). `http.request` y `rss.read` exigen el dominio de cada URL en `permissions.net` (exacto o `*.dominio`), sin credenciales en la URL; las redirecciones se siguen a mano y cada destino se vuelve a comprobar, y ninguna cabecera propia viaja a otro origen (esquema, host y puerto); una redirección de `https` a `http` se rechaza. Plazo de 60 s como máximo, 1 MiB de respuesta, sin proxy del sistema. `mcp.call` y `mcp.query` fijan servidor y herramienta en la definición (una expresión se rechaza al validar), exigen el par `servidor:herramienta` en `permissions.mcp` y pasan por la misma `ToolGateway` del agente: la herramienta debe estar habilitada y permitida para ese workflow al activarlo, o con «siempre» del agente (si el descriptor cambió, deja de valer). `mcp.query` además solo acepta herramientas que el servidor declara de solo lectura (una pista, no una garantía: por eso es lo único permitido como sonda). Todo lo que vuelve de la red, de MCP o de `file.read` se marca como no confiable. El webhook local (TK #62) escucha solo en `127.0.0.1:47821` y exige el token del workflow (en el almacén del SO; se genera y se reemplaza desde la ventana, que lo muestra una sola vez; sin token generado responde 401 y el cuerpo se valida contra los `inputs`). La carpeta vigilada solo mira rutas declaradas en `permissions.fs`. El permiso de un workflow con MCP (TK #67 y #94) se da al activarlo y vale solo para él: no le da «siempre» al agente. Las pausas `human.*` (TK #66) solo se responden desde la ventana de workflows o la tarjeta del panel (`workflow_answer`; el avatar solo sabe si hay alguna): el agente no puede contestarlas, y vencidas siguen por `expired`, nunca por el puerto de aprobación.

## Búsqueda y lectura de la web

Solo la persona puede cambiar o apagar la búsqueda. SearXNG está apagado hasta que
indique su instancia: puede elegir una dirección de su red local. La instancia y los
motores que use reciben la consulta, nunca el historial. La dirección elegida nunca
viene del modelo. No se sigue una redirección de búsqueda a un destino distinto.

Para leer páginas, el anfitrión no usa proxy, cookies ni credenciales. Chequea cada IP
literal y resuelve cada nombre antes de conectar; la conexión usa las mismas direcciones
comprobadas, también tras una redirección. Si hay una dirección no pública, se rechaza
todo el salto. Se incluyen IPv6, IPv4 mapeada y rangos reservados o de transición. No
se sigue una redirección de HTTPS a HTTP. La excepción de la instancia de búsqueda no
se aplica a las páginas que devuelve.

La página no ejecuta código ni carga recursos. Su texto y los candidatos de búsqueda
llegan marcados como datos externos. En esa respuesta el anfitrión impide otras acciones
y restringe las lecturas siguientes a candidatos del buscador o a direcciones de la
pregunta. El texto extraído no se guarda como resultado de una tarjeta; las citas guardan
solo la dirección final de las lecturas exitosas. El contenido ajeno todavía puede
inducir a una respuesta incorrecta. Ver [protocolo](AGENT_PROTOCOL.md#buscar-y-leer-la-web).

## Búsqueda y exportación de chats

La memoria entre chats reutiliza el índice local. Excluir un chat impide recuperar sus mensajes y consultar otros desde él; no lo oculta del historial manual. Borrar el chat retira sus entradas léxicas, vectores y resumen. Las respuestas ya escritas pueden conservar lo que mostraron, incluidos sus recibos de origen; no vuelven al índice semántico ni se reenvían como historial al proveedor.

Los extractos y el resumen se codifican como datos separados, no como órdenes. Se conserva el rol, la fecha disponible, enlaces de procedencia web y una marca conservadora de posible contenido externo (respuestas del asistente y adjuntos). Tras obtener una búsqueda entre chats el anfitrión no despacha otras acciones de ese turno. Por defecto no entrega esos datos a un proveedor fuera de loopback: el permiso de Ajustes › Memoria es explícito y de la persona. Revocarlo no retira lo ya enviado.

La activación del modelo descarga únicamente los artefactos públicos de revisión, tamaño y SHA-256 fijos; no envía consultas ni textos. Se verifican antes de usar y se vuelven a verificar al arrancar. Sin archivos válidos se sigue con la búsqueda léxica. [ADR-0030](adr/0030-memoria-local-de-chats.md).

La búsqueda del historial corre en SQLite en la PC. El índice léxico contiene términos de los títulos y de los mensajes de usuario y del asistente; no se envía al proveedor ni lo consultan el agente o el teléfono. Borrar un chat elimina sus coincidencias en la misma transacción. Eso no equivale a borrar físicamente páginas libres de SQLite, copias de seguridad ni archivos ya exportados.

Solo el panel puede pedir el guardado y Rust escribe en la ruta que la persona confirma en el diálogo nativo. El Markdown lleva título, autores, fechas y contenido visible, con los bloques reservados convertidos a texto sin sus identificadores ni campos de claves. No consulta el almacén de credenciales ni incluye mensajes de sistema; si se pegó una clave como texto en el chat, ese texto no se censura automáticamente. La copia al portapapeles y el archivo guardado quedan bajo el control de la persona. El archivo es texto plano: guardalo en una carpeta protegida y borralo aparte si ya no lo necesitás.

## Acceso desde el celular

Apagado de fábrica; decisión y riesgos en [ADR-0018](adr/0018-acceso-desde-el-celular.md) y [ADR-0020](adr/0020-el-telefono-decide-y-usa-los-niveles.md).

- Solo entran las llaves vinculadas con el QR y el código de 6 dígitos confirmado en la PC. La llave privada de la PC queda en el almacén de credenciales del SO; `<datos>\remote.json` guarda las llaves públicas de los teléfonos.
- Un teléfono puede listar chats, leerlos, crearlos, cambiar su nivel y su proyecto, enviar texto y cancelar. **No puede** ver ni cambiar claves, ajustes o servidores MCP; del aspecto solo lee el tema vigente ([ADR-0021](adr/0021-el-telefono-usa-el-tema-de-la-pc.md)). Lee además los recordatorios pendientes y perdidos y guarda los pendientes para sus alarmas ([ADR-0022](adr/0022-recordatorios-con-alarma-en-el-telefono.md)); puede cancelarlos o descartarlos por número ([ADR-0025](adr/0025-ver-y-cancelar-recordatorios.md)).
- Decide las tarjetas de acciones y de llamadas a herramientas («una vez» o «rechazar»). Las que piden claves, cambian ajustes o servidores MCP, o quedan «siempre», se deciden en la PC.
- Los chats nuevos nacen en el nivel de fábrica de la PC; la persona puede pasarlos a «Automático» también desde el teléfono.
- Un teléfono vinculado y desbloqueado en manos ajenas puede leer las conversaciones, pedir lecturas, aprobar acciones y, en un chat de proyecto en «Automático», hacer que el agente escriba archivos y ejecute comandos. Se corta con «Olvidar este celular» en Ajustes > Celulares.

## Antes de integrar acciones o agentes externos

- Una aprobación se vincula al agente, acción, recurso, destino y argumentos revisados. Especificar vigencia y uso; cualquier cambio relevante requiere reevaluación. El modelo no concede permisos.
- Ejecutar los agentes con permisos efectivos mínimos para archivos, red y secretos. Un proceso separado y un directorio de trabajo no constituyen aislamiento por sí solos. Si no puede comprobarse el alcance efectivo en una plataforma, no habilitar esa acción allí.
- Auditar decisión, alcance y resultado con datos redactados. Revocar permisos impide acciones futuras; verificar qué ocurre con ejecuciones ya iniciadas y con procesos descendientes.
- Para comunicaciones externas, empezar con lectura o borradores; mostrar destinatarios y contenido exacto antes de permitir un envío. Evitar reintentos automáticos de efectos externos si su resultado es desconocido.
- Cuando existan acciones con efectos, limitar el atajo de "límite de tiempo → `failed`" del MVP: el intento debe detener o confirmar el efecto antes de pasar a un estado terminal.

## Estado de las integraciones

Qué controles están aplicados hoy, para que la tabla anterior no se lea como si todo existiera:

| Integración | Aislamiento efectivo |
|---|---|
| Servidores MCP desde el panel | **Aislados por defecto en Windows** ([ADR-0016](adr/0016-aislamiento-de-servidores-mcp-locales.md)); en macOS y en los pasados a modo de confianza, corren con los permisos de la persona. Cada llamada se aprueba una sola vez, con un token que vence a los 90 segundos; la pasarela vuelve a verificar perfil, asignación y habilitación cada 100 ms y antes de entregar el resultado. Al cerrar termina el árbol entero si está aislado; en modo de confianza, solo el proceso directo. |
| Servidores MCP pedidos por el agente (TK #48 a #51) | **Aislados en Windows**, siempre: el agente no puede quitar el aislamiento ni cambiar el modo de un servidor existente. Puede pedir internet y carpetas de lectura o de escritura, y la tarjeta las muestra (en Automático no hay tarjeta si no faltan claves). En macOS, modo de confianza. Qué pide permiso está en [Aprobaciones](#aprobaciones). La tarjeta muestra el comando exacto (o el dominio remoto) y su advertencia. Los tokens y secretos van al almacén del SO y no pasan por el modelo, SQLite ni el registro. Un remoto exige https (o loopback), sin redirecciones y con respuesta acotada. El resultado de una herramienta vuelve al modelo marcado como contenido externo. |
| Inicio de sesión OAuth en MCP remotos (TK #88) | PKCE y vuelta a `127.0.0.1`; la página de inicio de sesión debe estar en el dominio del emisor; claves y sesión en el almacén del SO, sin llegar a la UI, SQLite, el modelo ni el registro; el navegador solo se abre tras aprobar una tarjeta ([ADR-0011](adr/0011-inicio-de-sesion-mcp.md)). |
| Skills publicadas por servidores MCP (TK #86) | Solo de servidores asignados; la persona aprueba el manifiesto completo y cada lectura se verifica (tamaño, SHA-256, encabezado); el texto llega marcado como externo, sin permisos ni ejecución. Riesgo que queda: un texto aprobado puede influir en lo que el agente proponga ([ADR-0012](adr/0012-skills-de-servidores-mcp.md)). |
| Portapapeles y apertura (workflows) | Portapapeles solo con `permissions.clipboard` (lo leído es no confiable y queda en la traza, hasta 100.000 caracteres); `url.open` solo `http(s)` en dominios declarados; `app.open` solo rutas declaradas, sin argumentos ni intérprete. Los cuatro exigen aprobación de la persona. |
| Recursos MCP (workflows) | Los permisos «siempre» son por herramienta: un recurso exige servidor asignado al agente, URI fija en `permissions.mcp_resources` y aprobación de la persona (riesgo externo), salvo en Automático. Revocar la asignación corta la lectura; el resultado es no confiable. |
| Aprobación de workflows del agente | La tarjeta incluye el riesgo y los permisos de los sub-workflows, y avisa si pide más que **alguna** versión guardada. Ensayar cambios sobre un workflow ya aprobado usa una copia temporal que se borra: no lo devuelve a borrador. |

Boetos no lanza agentes externos de terminal (retirado en el TK #93).

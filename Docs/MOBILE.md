# La app del teléfono y cómo trabaja con el agente

La app Android **no tiene un agente propio**: es un control remoto del Boetos de tu computadora. El modelo, las herramientas, las claves, los archivos y el historial siguen en la PC; el teléfono escribe, muestra y decide. Por eso la PC tiene que estar encendida, con Boetos abierto y con el acceso activado.

Decisiones: [ADR-0018](adr/0018-acceso-desde-el-celular.md) (túnel y vinculación), [ADR-0020](adr/0020-el-telefono-decide-y-usa-los-niveles.md) (niveles y tarjetas), [ADR-0023](adr/0023-envios-del-telefono-sin-duplicados.md) (reintentos de envío) y [ADR-0024](adr/0024-actividad-y-paginas-para-el-telefono.md) (respuesta en curso y páginas). Compilar e instalar: [mobile/README.md](../mobile/README.md). Solo Android (11 o más nuevo); iOS no se compila.

## Arquitectura

```mermaid
flowchart LR
  subgraph Phone["Teléfono Android (mobile/)"]
    UI["Pantallas Svelte"] --> Cmd["Comandos Tauri"]
    Cmd --> Client["boetos-remote: Client"]
    Cmd --> Vault["Huella o PIN + Android Keystore"]
    Cmd --> Voice["Dictado y lectura del teléfono"]
  end
  Client <-->|"iroh: conexión cifrada, directa o por relay"| Server
  subgraph PC["Computadora (Boetos abierto)"]
    Server["boetos-remote: Server"] --> Host["remote_ipc.rs: qué puede pedir un teléfono"]
    Panel["Panel de escritorio"] --> Chat
    Host --> Chat["ChatService: una respuesta por chat"]
    Host --> Cards["resolve_proposal: decidir tarjetas"]
    Panel --> Cards
    Chat --> Orq["Orquestador: el agente"]
    Orq --> Model["Proveedor del modelo"]
    Orq --> Tools["Herramientas: memoria, proyectos, MCP, workflows"]
    Chat --> DB[("SQLite")]
    Host --> DB
  end
```

| Pieza | Dónde | Qué hace |
|---|---|---|
| Pantallas | `mobile/src/` | Lista de chats por proyecto, conversación, tarjetas y voz. `state.ts` es el estado sin DOM; el Markdown y los bloques del agente se interpretan con el código del escritorio (`src/shared`) |
| Comandos | `mobile/src-tauri/src/lib.rs` | Lo único que la parte web puede pedir: desbloquear, vincular, olvidar, listar, leer, crear, configurar, enviar, decidir y cancelar, más la voz |
| Protocolo y túnel | `crates/boetos-remote/` | Los dos extremos, sin Tauri ni SQLite. Protocolo `boetos/remote/5` |
| Puerta de entrada en la PC | `src-tauri/src/remote_ipc.rs` | Implementa `RemoteHost`: traduce cada pedido a las mismas operaciones que usa el panel y aplica los límites del teléfono |
| Agente | `src-tauri/src/chat_ipc.rs`, `orchestrator.rs` | El mismo del escritorio: no distingue de dónde vino el mensaje |

La PC guarda también las respuestas detenidas o fallidas. El teléfono muestra el texto y su estado al consultar el chat, sin leerlo en voz alta. Una propuesta que la PC ya había emitido sigue visible y se decide según los permisos habituales. Se actualizan ambos extremos: un cliente anterior no distinguiría esos mensajes de una respuesta completa. Reintentar y regenerar se hacen desde el panel de la PC.

## Vincular

La PC abre la red solo si activás **Ajustes › Celulares**. Cada aparato tiene su propio par de llaves; la privada no sale de él.

```mermaid
sequenceDiagram
  actor P as Persona
  participant PC as Boetos (PC)
  participant T as App Android
  P->>PC: Vincular un celular
  PC-->>P: QR (llave pública, direcciones y permiso de un uso, 2 minutos)
  P->>T: Escanea el QR
  T->>PC: Pide vincularse, por el túnel cifrado
  PC-->>P: Muestra un código de 6 dígitos
  T-->>P: Muestra el mismo código
  P->>PC: Confirma que coinciden (hasta 60 s)
  PC-->>T: Vinculado
  T->>T: Guarda su llave con Android Keystore
```

El código depende de las dos llaves: quien fotografíe el QR y se adelante produce un código distinto del que muestra tu teléfono.

## Un mensaje, de punta a punta

```mermaid
sequenceDiagram
  participant T as Teléfono
  participant H as remote_ipc (PC)
  participant C as ChatService
  participant A as Agente
  participant D as SQLite
  participant P as Panel
  T->>H: Send(chat, texto, id del envío)
  H->>C: Reserva el chat (si ya responde: busy)
  H->>D: Busca o guarda el mensaje por id del envío y dispositivo
  alt mensaje nuevo
    H-->>P: Aparece en el panel
    H-->>T: Accepted
    H->>C: answer()
    C->>A: Historial, nivel y proyecto del chat
    loop mientras responde
      A-->>C: Texto
      C-->>T: Fragment
    end
    C->>D: Guarda la respuesta
    C-->>P: Aparece en el panel
    H-->>T: Done (respuesta)
  else reintento de un envío guardado
    H-->>T: Accepted y Done (mensaje ya guardado)
  end
```

La respuesta corre en la PC en su propia tarea: **si el teléfono se desconecta, termina igual** y queda guardada. Al volver, la app la lee del historial.

Volver a la lista o cambiar de chat no cancela un envío, ni siquiera si todavía está creando el chat. Si falla antes de que la PC confirme haber guardado el mensaje, la app avisa y deja el texto en su chat. Al tocar «Enviar» de nuevo sobre ese texto, reutiliza el id del envío: si se perdió la confirmación pero la PC ya lo guardó, no guarda otro mensaje ni vuelve a pedirle una respuesta al agente.

Cada chat conserva su borrador en memoria, incluso un chat que todavía no se creó. Al bloquearse se retiran de la interfaz el historial y las respuestas parciales. Después de autenticarte volvés al chat abierto con su borrador y la app vuelve a leer el historial de la PC. Android puede cerrar el proceso en segundo plano: los borradores no se guardan en disco y en ese caso se pierden.

## Fotos

El mensaje puede llevar hasta 4 fotos. El teléfono las achica antes de enviarlas y la PC les quita los metadatos,
las guarda con las del panel y rechaza el envío (`no_vision`) si el modelo elegido no admite imágenes. Se ven en la
computadora; en el teléfono quedan mencionadas en el chat ([ADR-0028](adr/0028-imagenes-en-el-chat.md)).

## Cuando el agente pide permiso

El [nivel de aprobación](SECURITY_MODEL.md#aprobaciones) es de cada chat y se elige desde el panel o desde el teléfono. Si una acción necesita permiso, la respuesta trae una tarjeta.

```mermaid
sequenceDiagram
  participant T as Teléfono
  participant H as remote_ipc (PC)
  participant A as Agente
  A-->>T: Respuesta con una tarjeta
  T->>H: Resolve(chat, tarjeta, once o reject)
  H->>H: ¿Es una tarjeta que el teléfono puede decidir?
  alt acción o llamada a herramienta, sin claves
    H->>H: resolve_proposal (lo mismo que el botón del panel)
    H->>A: Si no quedan tarjetas, sigue la respuesta
    A-->>T: Continúa en vivo
  else claves, ajustes, servidores MCP o «siempre»
    H-->>T: on_computer: se decide en la PC
  end
```

La app muestra los botones, pero **quien decide qué se puede es la PC** (`phone_card` en `remote_ipc.rs`). Una tarjeta ya decidida devuelve `expired`.

## Proyectos

Un chat vinculado a un proyecto hace que el agente lea su `AGENTS.md` y pueda listar, buscar, leer y editar archivos, y ejecutar comandos en esa carpeta de la PC ([ADR-0019](adr/0019-chats-de-proyecto.md)). Desde el teléfono ves los chats agrupados por proyecto, primero el grupo con actividad más reciente, abrís uno nuevo y cambiás el proyecto de un chat. Si el proyecto elegido para un chat nuevo ya no existe, la PC avisa y no crea el chat. Al teléfono solo viaja el nombre del proyecto y su identificador, no la carpeta.

## Tema

La app se ve con el [tema](ANIMATION_CATALOG.md#temas-de-personaje) elegido en la PC: mismos colores, saludo y personaje, dibujado con el código del escritorio. Lo pide al mostrar la lista y al volver a primer plano, y recuerda el último para la pantalla de bloqueo. Se elige solo en la PC ([ADR-0021](adr/0021-el-telefono-usa-el-tema-de-la-pc.md)); el icono de la app no cambia.

## Recordatorios

Al pedirle al agente «avisame a las 9», desde el teléfono o la PC, suena en los dos. La app programa una alarma propia, que funciona cerrada, sin conexión y tras reiniciar (una vez desbloqueado el teléfono; si la hora cae durante el arranque, el aviso puede aparecer sin sonido). Lo creado o cancelado en la PC llega al abrir la app. La primera vez pide permiso para mostrar avisos ([ADR-0022](adr/0022-recordatorios-con-alarma-en-el-telefono.md)).

Debajo de los chats se listan los pendientes y los **perdidos** (los que la PC no pudo avisar) con su fecha y hora; desde ahí se cancela uno pendiente, con confirmación, o se descarta uno perdido ([ADR-0025](adr/0025-ver-y-cancelar-recordatorios.md)). En la PC la misma lista está en Actividad.

## Lugares

«Guardar dónde estoy» crea un lugar y sobre él se anotan avisos al llegar o al salir. Todo queda en el teléfono y lo comprueban las geocercas de Android, sin conexión ni servicios de Google ([ADR-0037](adr/0037-lugares-y-camara-en-el-telefono.md)). Radio mínimo: 150 m. La ubicación «todo el tiempo» se pide al crear el primer aviso.

## Qué puede y qué no

| Desde el teléfono | Solo en la PC |
|---|---|
| Listar, leer y crear chats; escribir y detener respuestas | Claves e inicios de sesión |
| Cambiar el nivel y el proyecto de un chat | Ajustes y servidores MCP |
| Aprobar una vez o rechazar acciones y herramientas; contestar preguntas del agente | Permisos «siempre» |
| Dictar, escuchar las respuestas, manos libres | Registrar proyectos, vincular y olvidar teléfonos |

La voz usa los motores del teléfono: el audio no pasa por la PC. El reconocedor de Android puede enviarlo a su fabricante, según su configuración.

## Conexión

- [iroh](https://www.iroh.computer) intenta una conexión directa y, si la red no lo permite, pasa por un relay público. Va cifrada entre los dos aparatos: el relay ve direcciones IP y volumen, no el contenido.
- Una conexión que se cortó sin aviso (cambió la red o se reinició la PC) se descarta a los 6 segundos y las lecturas se repiten solas. Enviar o decidir no se reintenta automáticamente: antes se comprueba la conexión.
- La app muestra bajo la lista de chats si la conexión es directa o por relay, y la PC lo anota en su registro (identifica al teléfono por los primeros 8 caracteres de su llave pública).
- Si la PC olvidó el teléfono, el pedido siguiente lleva la app a la pantalla del QR, con el motivo, para vincular de nuevo.
- La app no recibe avisos de la PC: con un chat o la lista a la vista, pregunta cada 3 s y muestra si la PC está respondiendo (también si la respuesta empezó allá) y el botón de detener. Al reconectar no se sigue el texto en vivo: aparece la respuesta terminada.
- Un chat abre con lo último (hasta 40 mensajes o 256 KiB) y «Cargar mensajes anteriores» trae el resto. La lista llega de a 50 chats, ordenados por actividad, con «Cargar más chats». Una lectura se descarta solo tras 6 s sin recibir nada.
- Para usar el protocolo `boetos/remote/4`, actualizá la app Android y el Boetos de la PC juntos; una app anterior recibe el aviso de versión incompatible. La vinculación guardada no cambia.

## Seguridad y límites

- Apagado de fábrica. Una llave sin vincular no puede pedir nada. Hasta 10 teléfonos.
- Android oculta el contenido de Boetos en «apps recientes» desde que salís de la app. Desde Android 13 se desactiva solo la miniatura de «recientes»: todavía podés tomar capturas. En Android 11 y 12 se usa `FLAG_SECURE`, que también bloquea las capturas de pantalla de la app.
- La app pide huella o PIN al abrirla. Al pasar a segundo plano arranca un plazo de un minuto: si volvés antes, la sesión sigue abierta; si vence, se cierra la conexión y se descarta la vista de los chats. Si Android suspendió la ejecución del temporizador, se comprueba el plazo al volver, antes de restaurar el chat. Solo se conservan aparte en memoria los borradores y lo necesario para volver al chat y reintentar envíos.
- Las llaves autentican **aparatos, no personas**. Un teléfono vinculado y desbloqueado en manos ajenas puede leer tus chats, aprobar acciones y, en un chat de proyecto en «Automático», hacer que el agente escriba archivos y ejecute comandos. Si perdés el teléfono: **Ajustes › Celulares › Olvidar este celular**. Olvidarlo corta la conexión y además detiene las respuestas, comandos y ejecuciones que ese teléfono puso en marcha, incluido lo delegado. La misma pestaña lista los chats que conservan el nivel que les puso un teléfono y permite volverlos a Semiautomático. Una desconexión (sin señal, modo avión, app cerrada) no detiene nada, y **apagar el acceso desde el celular** tampoco: corta las conexiones y lo que estaba en marcha termina; para detenerlo, olvidá el teléfono.
- Los relays públicos no garantizan servicio; alcanzan para uso personal.
- Todavía no hay avisos en el teléfono. El APK publicado es de desarrollo, firmado con una llave de depuración, y no está en Google Play. Qué se probó a mano y qué no: [Estado](IMPLEMENTATION_STATUS.md).

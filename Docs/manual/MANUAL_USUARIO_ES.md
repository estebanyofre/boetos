# Manual de usuario de Boetos

> English version: [USER_MANUAL_EN.md](USER_MANUAL_EN.md)

Boetos es tu asistente de escritorio: un avatar siempre a mano y un panel de conversación. Le pedís cosas («Dejá, yo me encargo»), él coordina a sus agentes, usa herramientas, recuerda lo importante y te avisa cuando hay novedades.

## Índice

1. [Instalación y primer arranque](#1-instalación-y-primer-arranque)
2. [El avatar](#2-el-avatar)
3. [El panel y los atajos](#3-el-panel-y-los-atajos)
4. [Conversar con Boetos](#4-conversar-con-boetos)
5. [Elegir el modelo: clave o cuenta de ChatGPT](#5-elegir-el-modelo-clave-o-cuenta-de-chatgpt)
6. [Voz: dictar, escucha activa y respuestas habladas](#6-voz-dictar-escucha-activa-y-respuestas-habladas)
7. [Agentes y actividad](#7-agentes-y-actividad)
8. [Automatizaciones (cron y hooks)](#8-automatizaciones-cron-y-hooks)
9. [Proyectos](#9-proyectos)
10. [Memoria](#10-memoria)
11. [Skills](#11-skills)
12. [Servidores MCP](#12-servidores-mcp)
13. [Perfiles de modelo](#13-perfiles-de-modelo)
14. [Revisión de cambios](#14-revisión-de-cambios)
15. [Ajustes generales: inicio, tamaño, límites y sonidos](#15-ajustes-generales-inicio-tamaño-límites-y-sonidos)
16. [Privacidad y seguridad](#16-privacidad-y-seguridad)
17. [Atajos y variables de entorno](#17-atajos-y-variables-de-entorno)
18. [Solución de problemas](#18-solución-de-problemas)

---

## 1. Instalación y primer arranque

**Instalar.** Ejecutá el instalador `Boetos_<versión>_x64_es-ES.msi` (doble clic). Para desinstalar usá «Aplicaciones» de Windows. Si sos quien compila la app, el instalador se genera con `pwsh -File scripts\build-installer.ps1`.

**Primer arranque.** Aparece una pequeña pantalla de bienvenida y se cierra sola cuando el avatar y el panel están listos. Después ves al avatar sobre tu escritorio y un ícono de Boetos en la bandeja del sistema.

**Antes de conversar** tenés que elegir con qué modelo habla Boetos: abrí el panel, entrá en **Ajustes** (el ícono de controles) y completá la pestaña **Proveedor de conversación** ([sección 5](#5-elegir-el-modelo-clave-o-cuenta-de-chatgpt)).

La app es de **instancia única**: si ya está abierta, abrirla otra vez no crea una segunda.

## 2. El avatar

El avatar es un robot 2D que vive sobre tus ventanas, sin molestar: no toma el foco y deja pasar los clics que no caen sobre él.

- **Clic corto** sobre el avatar: abre el panel (y el avatar reacciona con un salto de sorpresa).
- **Mantener y arrastrar**: lo agarrás y lo movés; al soltarlo cae y aterriza.
- **Clic derecho**: menú del avatar (*Abrir panel*, *Mover avatar* a una esquina o al centro y *Ocultar avatar*).
- **Ícono de la bandeja**: *Abrir panel*, *Mostrar u ocultar avatar*, *Workflows*, *Mover avatar* (a las esquinas o al centro), *Tamaño del avatar* y *Salir de Boetos*. También muestra la revisión de cambios en curso y permite cancelarla.
- **Idioma**: español o inglés, en **Ajustes › General**. Cambia en el momento las ventanas, los dos menús, los avisos del sistema y las tarjetas de aprobación nuevas; una tarjeta ya mostrada conserva el idioma con el que se creó. La primera vez, Boetos usa el idioma de tu equipo. El agente te contesta en el idioma en que le escribís.
- **Aparece y desaparece con efectos**: al abrir la app se «materializa» con un destello; al cerrarla se desvanece.

### Qué te dice el avatar

El avatar cambia de animación según lo que pasa:

| Animación | Cuándo |
|---|---|
| Reposo / mirar | Está libre; te sigue con la mirada si pasás el cursor por encima |
| Escuchando (ondas a los costados) | El micrófono está abierto |
| Pensando | El agente está razonando una respuesta |
| Escribiendo / ejecutando | Está escribiendo la respuesta o trabajando en una tarea |
| Herramienta (llave y engranaje) | Está usando una herramienta |
| Éxito / aviso / error | Terminó bien, hay algo que mirar o falló |
| Dormido | Llevás un rato sin interactuar |

Cuando delega en otro agente desde el chat, el avatar muestra en qué anda: pensando (el otro agente planifica), trabajando, esperando una herramienta y analizando lo que volvió.

- **Insignia roja de micrófono** (abajo a la derecha): se ve a simple vista cuando el micrófono está activo. Un clic en ella lo apaga.
- **Frase de activación oída**: el avatar hace una reacción corta, suena un aviso y dice «Te estoy escuchando».
- **Sonidos y efectos**: hay sonidos al cambiar de animación y al aparecer o desaparecer. Se apagan o regulan en [Ajustes › General](#15-ajustes-generales-inicio-tamaño-límites-y-sonidos).

### Personajes y temas

En **Ajustes › Avatar › Personajes y temas** elegís el asistente que preferís. Cada tema cambia el personaje, los colores de toda la app, el efecto con el que aparece al iniciar y el sonido. Tocá la tilde para dejarlo **por defecto**: el cambio se ve al instante. Los temas son carpetas: con *Abrir carpeta de temas* llegás a `themes` dentro de la carpeta de datos de Boetos; ahí podés copiar un tema nuevo, editar el `theme.json` de uno existente (colores, efecto, sonido) o borrar su carpeta, y después tocar *Recargar temas*. Los temas integrados no se pueden borrar; si un tema propio tiene un error, se omite y se avisa en la lista sin afectar al resto. El formato está explicado en el [catálogo de animaciones](../ANIMATION_CATALOG.md#temas-de-personaje).

En **Ajustes › Avatar** hay también una galería con todas las animaciones y su descripción. Con «movimiento reducido» activado en tu sistema, las animaciones se simplifican.

## 3. El panel y los atajos

El panel es la ventana de conversación. Está siempre listo (precreado), así que abre al instante.

- **Abrir/ocultar**: `Ctrl+Mayús+Espacio` (en macOS `⌘+Mayús+Espacio`), un clic en el avatar o *Abrir panel* en la bandeja. Al abrir, el campo de texto queda listo para escribir.
- **Mover el avatar al centro**: `Ctrl+Mayús+Alt+Espacio`.
- **Dictar sin abrir nada (push-to-talk)**: mantené `Ctrl+Mayús+M`, hablá y soltá para enviar.
- **Cambiar el tamaño**: arrastrá los bordes y las esquinas, o usá los botones *Chico / Normal / Grande* de Ajustes › General. El tamaño se recuerda.
- **Cerrar**: la X de la cabecera (solo oculta el panel; no cierra la app).

Arriba tenés: *Nueva conversación*, *Historial de conversaciones*, *Actividad de agentes* (con un contador de lo que está pasando), *Workflows* y *Ajustes*.

## 4. Conversar con Boetos

Escribí en el campo inferior y enviá con Enter o con el botón de enviar. Boetos responde en streaming (se ve cómo escribe).

- **Historial**: ícono del reloj. Podés **fijar** las conversaciones importantes, **renombrarlas** con el lápiz o borrarlas. Si hay más de 25, usá las flechas para cambiar de página.
- **Buscar un chat**: escribí palabras en el buscador del historial y presioná Enter. «reunion» encuentra «reunión», tanto en títulos como en mensajes; alcanza con el comienzo de la palabra. Si el resultado es un mensaje, al abrirlo vas directo a ese punto del chat.
- **Copiar y exportar**: el botón debajo de cada mensaje lo copia en Markdown; el de cada bloque de código copia solo el código. Para guardar un chat completo, elegí **Exportar a Markdown** en su fila del historial y confirmá dónde guardarlo. El archivo incluye autores y las fechas que se conocen; no incluye claves guardadas ni los datos internos de las tarjetas. Revisá el contenido antes de compartirlo si escribiste datos sensibles en el chat.
- **Varios chats a la vez**: mientras uno responde podés abrir otro y escribir ahí. En el Historial, el que está trabajando dice «Pensando…» y el que ya terminó, «Respuesta nueva»; un punto en el ícono te avisa.
- **Detener, reintentar y regenerar**: si detenés una respuesta o falla, lo que llegó queda guardado y marcado como incompleto. También podés verlo en el teléfono; ningún dispositivo lo lee en voz alta. En el panel, **Reintentar** vuelve a responder la última pregunta sin escribirla otra vez. **Regenerar** hace otra versión de una respuesta completa; usá **Versión anterior** o **Versión siguiente** para recorrerlas. Si ningún intento anterior pudo hacer cambios, Boetos vuelve a responder con sus herramientas habituales. Si ya pudo haber hecho algo, te avisa antes y el nuevo intento solo escribe texto.
- **Leer hacia arriba**: si subís mientras Boetos escribe, la vista se queda donde estás. La flecha ↓ te lleva a lo último.
- **Escuchar una respuesta**: debajo de cada respuesta hay un botón de reproducir ▶; vuelve a leerla en voz alta (con el motor de voz elegido).
- **Texto con formato**: las respuestas muestran títulos, listas, tablas y código. Los enlaces y las imágenes se ven como texto con su dirección: nada se abre solo.
- **Diagramas**: si la respuesta trae un diagrama Mermaid, se dibuja al terminar de llegar. Con *Ver código* y *Ver diagrama* cambiás de uno a otro; si no se puede dibujar, queda el código. Pedíselo así: «mostrámelo en un diagrama Mermaid».
- **Notas de herramientas**: cuando Boetos usa una herramienta (delegar, buscar en la memoria, programar algo…) lo ves como una pastilla aparte, por ejemplo «Listar agentes». Es información sobre lo que hizo, no parte de lo que dice; **no se lee en voz alta**.
- **Errores**: aparecen dentro del panel, nunca como ventanas emergentes.
- **Tareas largas**: si el pedido es una tarea, la ves avanzar en la actividad y Boetos te avisa cuando termina. Podés cancelarla desde la bandeja o desde la actividad: se detiene también lo que haya encargado a otros agentes. Salir de Boetos detiene todo; un workflow que esperaba tu respuesta la sigue esperando al volver a abrir.

**Imágenes.** Pegá, arrastrá o elegí hasta 4 imágenes: las ves antes de enviarlas y podés quitarlas. Se envían sin metadatos (tampoco la ubicación). Si el modelo elegido no admite imágenes, se avisa. El modelo recibe solo las del último mensaje: para que vuelva a mirar una anterior, tocá **Adjuntar de nuevo**. Se borran con el chat.

**La web.** Pegá una dirección HTTP o HTTPS pública y pedile que lea la página: no hace
falta instalar nada. Las direcciones locales o privadas están bloqueadas. Para buscar
por palabras, habilitá JSON en tu instancia **SearXNG** e ingresá su dirección en
**Ajustes › Web**. Ahí ves qué instancia recibe las consultas y podés cambiarla o apagar
la búsqueda. La consulta se comparte con esa instancia y los motores que configuraste
en ella. En **Manual** ves la consulta exacta y la instancia antes de aprobar; con los
otros niveles se trata como lectura. **Páginas leídas**, en el panel y el teléfono,
muestra las direcciones que Boetos abrió y pudo leer. Si no hay resultados, falla la
red o no se puede leer la página, Boetos te avisa.

**Mirá mi pantalla.** El botón de la pantalla abre el selector del sistema: elegís un monitor o una ventana, recortás si querés y ves exactamente lo que se va a adjuntar. Nada se envía hasta que mandás el mensaje, y las ventanas de Boetos no salen en la captura. Si Boetos necesita ver algo, te lo pide con un botón en el chat: no puede capturar por su cuenta, tampoco en Automático. Desde el teléfono también podés adjuntar fotos al mensaje.

**Revisor de riesgos.** En Automático, lo que parece peligroso (borrar mucho, cambiar permisos, enviar datos afuera) igual te pide permiso y dice por qué. Si pasa tres veces seguidas, el chat vuelve a Semiautomático. En Ajustes ves qué revisó y podés apagar la consulta al modelo. Puede equivocarse.

**Objetivos.** Debajo del campo de escritura, en «Objetivo», escribí qué querés lograr y, si querés, cómo saber que está listo. En «Topes y comprobación» elegís cuánto puede trabajar y, en un chat de proyecto, un comando que tenga que pasar. Boetos sigue solo hasta cumplirlo, llegar a un tope o trabarse, y se pausa si necesita tu permiso. Lo pausás o cancelás desde la PC o el teléfono.\n\n**Resumen de la mañana.** Se enciende en Ajustes, en Automatizaciones: hora, días y de dónde sacar. Deja hasta cinco tarjetas en un chat fijado; marcá «Me sirve» o «No me sirve» y borrá esas preferencias cuando quieras. Solo lee. Lo que junta viaja a tu proveedor del chat.\n\n**Lecciones.** En «Memoria», debajo del campo de escritura, «Buscar una lección» propone como mucho una forma de trabajar para la próxima vez; aprobala o deshacela en el mismo chat. En Habilidades podés editarlas, volver a una versión anterior y encender el repaso automático. No aprende de chats con contenido de afuera.\n\n**Gráficos y formularios.** Pedí «compará estos planes en un gráfico» o «armame un formulario para calcular la cuota». Se dibujan en el chat, marcados como contenido del agente. Sus botones solo escriben el mensaje; lo enviás vos.\n\n**Interrumpirlo.** Con la escucha activa y auriculares, hablá encima y se calla: lo que digas es tu mensaje siguiente. En Ajustes > Voz podés forzarlo o apagarlo. Las respuestas en voz alta empiezan con la primera frase.

**En el teléfono: fotos y lugares.** Sacá una foto desde el botón de cámara del chat. En la lista de chats, «Guardar dónde estoy» crea un lugar; después elegí «Recordame al llegar» o «al salir». No se envían a la computadora y funcionan sin conexión.

**Usar la PC.** En Ajustes > Sistema encendé «Usar la PC» y autorizá los programas. Pedile por ejemplo «escribí esto en el Bloc de notas»: el avatar señala el elemento y, según el nivel del chat, te pregunta. Para cortar: Escape, mové el mouse o «Detener». No toca contraseñas, bancos, terminales ni avisos de Windows, y no se usa desde el teléfono.

**Descubrir qué automatizar.** En Ajustes > Sistema encendé «Observar mi trabajo». Anota programa y título de ventana, cifrado y por 7 días, y te muestra lo que se repite. «Ver el pedido en el chat» lo deja escrito: lo enviás vos si querés. Se pausa desde la bandeja y «Borrar todo» la deja como nueva.\n\n**Contactos.** En Ajustes > Sistema poné tu nombre y creá una invitación; la otra persona la pega y los dos comparan el código. De fábrica no puede hacer nada: habilitá sus mensajes o sus horarios. Todo lo que sale lo ves antes. Si su PC está apagada se reintenta. Podés cortar el vínculo cuando quieras.

**Navegador de Boetos.** En Ajustes > Sistema permitilo. El agente abre páginas en un navegador aparte que ves. Si hace falta iniciar sesión, escribís usuario y clave en una tarjeta: quedan en Windows y el modelo no los ve. Segundo factor, CAPTCHA y pagos los hacés vos en la ventana.

### Cuando Boetos te pregunta

Si le falta un dato para seguir, te muestra **de una a seis preguntas**, una por paso. Elegís una opción (o varias, si lo permite) o escribís la tuya en **Otra respuesta**. Podés usar el teclado: `1`–`9` elige, `Enter` sigue y `Alt+←/→` va y viene.

Al final ves un **resumen**: tocá una respuesta para cambiarla y después **Enviar respuestas**, que manda todo junto. Lo que elegiste se conserva si cerrás el panel antes de enviar. Si en vez de contestar escribís otro mensaje, las preguntas se descartan y la conversación sigue.

### Cuándo te pide permiso

Debajo del campo de texto elegís **cuándo te pide permiso** en ese chat: **Manual** (siempre, también para leer), **Semiautomático** (lee sin preguntar y te pide permiso para lo que cambia algo; es el nivel inicial) o **Automático** (no te pide permiso). Hay una excepción: **enviar o invitar a otras personas** (un correo, una invitación) te pide permiso siempre, en cualquier nivel, mostrándote qué se va a enviar, y no se puede permitir «siempre»; un workflow no puede hacerlo. El cambio rige desde la próxima acción. En Ajustes › Agentes definís el nivel de los chats nuevos y retirás lo que hayas permitido siempre. Usá Automático con cuidado: un texto ajeno, como una web o un correo, podría hacerlo actuar sin que lo revises.

## 5. Elegir el modelo: clave o cuenta de ChatGPT

En **Ajustes › Proveedor de conversación** elegís con qué modelo conversa Boetos. Hay dos formas de acceso.

### Con tu cuenta de ChatGPT (sin clave)

Usa los modelos incluidos en tu plan de ChatGPT.

1. En **Familia** elegí **ChatGPT (tu cuenta)**.
2. Tocá **Continuar con ChatGPT**. Se abre el navegador: iniciás sesión en el sitio de OpenAI (tu contraseña nunca pasa por Boetos), aceptás que Boetos use tu plan y volvés.
3. Elegí un **Modelo** de los que ofrece tu cuenta y tocá **Guardar proveedor**.

Junto a la conversación aparece **Usando tu plan de ChatGPT**, con **Administrar uso** para ver y limitar el consumo en ChatGPT. Si llegás al límite, Boetos te avisa; nunca pasa a una clave de API por su cuenta.

**Cerrar sesión** revoca el acceso y borra los datos de la sesión; para entrar con otra cuenta usá **Usar otra cuenta**. También podés desconectar Boetos desde la configuración de ChatGPT.

Esta opción está en vista previa de OpenAI: no todas las cuentas o espacios de trabajo la permiten, y en los workflows no se puede limitar el largo de la respuesta.

### Con una clave de API

1. **Familia**: OpenAI (API), Anthropic (API), Google Gemini, Ollama (local) o compatible con OpenAI.
2. **URL base**: viene la oficial de cada familia; podés cambiarla (por ejemplo, un servidor propio). Con *Restaurar la URL por defecto* volvés a la oficial.
3. **Clave**: pegala y guardá. Se guarda **cifrada en el almacén de credenciales de tu sistema** y nunca vuelve a mostrarse, ni a vos ni al agente: podés reemplazarla o borrarla. Cada familia tiene su propia clave, y solo se envía a la dirección para la que la guardaste. Si cambiás la dirección, escribí la clave de la nueva; si volvés a la anterior sin haberla reemplazado, sigue funcionando.
4. **Modelo**: tocá *Cargar modelos del proveedor* para traer la lista del proveedor y elegí uno. Si no responde, podés escribir el nombre a mano.
5. **Guardar proveedor**.

Claude solo se puede usar con clave de API: Anthropic no permite que otras aplicaciones usen el inicio de sesión de Claude.ai.

## 6. Voz: dictar, escucha activa y respuestas habladas

En **Ajustes › Voz** elegís, por separado, el motor de **reconocimiento** (voz a texto) y el de **síntesis** (texto a voz). Todos son intercambiables:

- **En la nube**: OpenAI y Gemini (necesitan clave; se guarda cifrada).
- **Locales** (sin enviar tu voz a ningún lado): *whisper.cpp* y *faster-whisper* (hay que indicar el ejecutable y el modelo, o instalar `faster-whisper` en Python).
- **Del sistema (Windows)**: reconocimiento nativo, sin red ni claves; necesita el idioma de voz instalado en Windows (Configuración › Hora e idioma › Idioma y región).
- **Del navegador**: *Web Speech* (usa el reconocimiento integrado del sistema web).
- **Voz del sistema** para la síntesis.

Después de elegir, **Guardar**. También podés elegir el idioma de la voz (español o inglés).

### Tres formas de hablarle

1. **Botón del micrófono** (en el campo de texto): empieza a dictar; tocalo de nuevo para terminar. Lo dictado queda en el campo y podés corregirlo antes de enviar. Con *escribir lo que voy diciendo* ves el texto aparecer en vivo.
2. **Escucha activa** (botón de los auriculares): Boetos escucha de forma continua y solo abre un mensaje cuando oye tu **frase de activación** (por defecto «hola boetos»). Al oírla suena un aviso, el avatar reacciona y dice «Te estoy escuchando». Lo que digas a continuación es el mensaje. Sigue encendida aunque cierres el panel: podés ir hablando y Boetos te responde en voz alta. Se apaga solo si tocás de nuevo el botón o la insignia roja del avatar; si un problema le impide seguir (permiso del micrófono, clave), te avisa. Mientras piensa o habla no te escucha, y lo que necesite tu aprobación se decide en el panel. *Con un motor de nube, todo lo que hables mientras está encendida se envía a ese motor: conviene un motor local.*
3. **Push-to-talk global**: mantené `Ctrl+Mayús+M` desde cualquier aplicación, hablá y soltá: el mensaje se envía. Si soltás antes de que el micrófono llegue a abrirse, no se envía nada. Un dictado en el que no se oye a nadie (con el atajo o el botón) se cierra solo a los 12 segundos.

### Envío por silencio y respuestas habladas

- **Enviar solo tras N segundos de silencio** (por defecto 3; 0 = no enviar solo).
- **Frase de escucha activa**: se puede cambiar (vacía = sin escucha activa).
- **Decir «te estoy escuchando»**: se puede apagar.
- **Leer las respuestas en voz alta**: activalo en la pestaña Voz, o reproducí una respuesta puntual con ▶.

Mientras Boetos habla o responde, no te escucha (para no oírse a sí mismo).

## 7. Agentes y actividad

**Ajustes › Agentes.** *Boetos* es el agente con el que conversás: coordina a los demás, les encarga tareas y las supervisa. Podés:

- Cambiar sus **instrucciones**, su **modelo** (se elige de la lista del proveedor) y su máximo de vueltas.
- Crear **subagentes** especializados (por ejemplo, un «Investigador») con sus propias instrucciones y modelo. También los puede crear Boetos, incluso **temporales**, para una sola tarea: cuando terminan salen de la lista, y lo que hicieron queda en Actividad. Cuando un resultado va a usarse en otro paso, el subagente tiene que citar de dónde sacó cada afirmación (**S1**, **S2**…); lo que no leyó aparece como «sin fuente», y si no logra un resultado válido la ejecución falla en lugar de entregarlo.
- Elegir la **aprobación en los chats nuevos** y retirar lo que hayas **permitido siempre** ([cuándo te pide permiso](#cuándo-te-pide-permiso)).

**Actividad de agentes** (ícono con contador, arriba). Muestra las ejecuciones en vivo: quién las lanzó, el objetivo, el estado, los **tokens** que consumió y el **registro paso a paso**. «≈» indica que el número es aproximado porque el proveedor no informó todo. Podés detener una ejecución.

**Topes.** Cada ejecución y cada respuesta tiene un tiempo y una cantidad de tokens máximos (30 minutos y un millón, de fábrica). Si se pasa, se detiene y te lo dice. También se corta sola si repite la misma acción sin avanzar. Los topes se cambian en **Ajustes › General**.

Los agentes pueden además **avisarte**: mostrar una notificación del sistema, abrir un **chat nuevo** con un mensaje y, si hace falta, **decirlo en voz alta**.

## 8. Automatizaciones (cron y hooks)

**Ajustes › Automatizaciones.** Hay dos tipos:

- **Schedule**: despierta a un agente en horarios que vos definís.
- **Hook**: lo despierta cuando pasa algo (`app_started`, `run_completed`, `run_failed`, `conversation_message`).

Al crear un schedule se usa el **escritor de cron**: elegís la frecuencia (cada N minutos, cada hora, todos los días, de lunes a viernes, un día de la semana, un día del mes) y la hora, o escribís la expresión a mano. Debajo ves **los próximos 3 disparos**. Es la hora **local** de tu equipo.

Formato cron: 5 campos `minuto hora día mes díaSemana` o 6 con los **segundos primero**.

| Expresión | Significa |
|---|---|
| `0 9 * * mon-fri` | Lunes a viernes a las 09:00 |
| `*/15 * * * *` | Cada 15 minutos |
| `24 17 * * *` | Todos los días a las 17:24 |
| `1 0 1 * * *` | Todos los días a las 01:00:01 |
| `0 0 1 * *` | El día 1 de cada mes a medianoche |

Acepta `*`, listas (`1,15`), rangos (`1-5`), pasos (`*/10`) y nombres (`mon`, `jan`). **No se aceptan disparos más seguidos que cada 60 segundos.**

Cuando un schedule termina bien, Boetos te deja el resultado en un **chat nuevo** y una **notificación del sistema** (salvo que el propio agente ya haya avisado). Un tope por hora evita ráfagas. Cada automatización tiene su propio nivel de aprobación: si necesita tu permiso, te avisa y deja la tarjeta en un chat, sin frenar lo demás. Para cambiar ajustes, servidores MCP o workflows te la deja siempre, también en Automático.

Las automatizaciones solo corren **con Boetos abierto**: si el equipo estuvo apagado o suspendido, los horarios perdidos de un schedule se descartan.

### Workflows automáticos

Además de los schedules y hooks de agentes, Boetos puede ejecutar **workflows** solos, sin gastar al agente en cada medición. Un workflow en estado **activo** se dispara así:

- **Por horario** (`trigger.schedule`): una expresión cron en hora local, como arriba. Si el equipo estuvo apagado o suspendido, la política `catchup` decide: **descartar** lo perdido, **correr una vez** al volver, o **recuperar todos** los disparos (con un tope).
- **Cada cierto tiempo** (`trigger.interval`): cada N, contado desde el último run.
- **Si algo cambió** (`trigger.poll`): mide un valor cada cierto tiempo y solo sigue cuando el resultado cambió (un valor distinto, un id nuevo, o un número o fecha mayor). La primera medición al activar solo guarda el valor, sin avisar. Podés pedir que el cambio se sostenga un tiempo antes de disparar (`for`): si vuelve atrás antes, no pasa nada. Si el workflow falla, el cambio se vuelve a detectar en la medición siguiente.
- **Cuando pasa algo** (`trigger.hook`): los mismos eventos de los hooks, más `workflow_finished` y `workflow_failed`, para encadenar workflows o reaccionar a un fallo.

Hay topes propios para los disparos automáticos de workflows (por hora y simultáneos) y un interruptor para **pausar todos los workflows**. Se ven en la ventana **Workflows**: el botón de grafo de la barra del panel, «Workflows» en el menú de la bandeja o «Ver en el editor» en la tarjeta que propone el agente. Ahí ves la lista (estado, quién lo creó, último resultado y próxima ejecución), el lienzo con cada paso y sus conexiones, la lista de pasos (para teclado y lector de pantalla) y el JSON. Elegí una ejecución para ver el camino que recorrió y, al tocar un paso, qué entró, qué salió y si falló. Desde ahí también aprobás, activás, pausás, ejecutás (con ensayo en seco), borrás o **importás** un workflow pegando su JSON: queda como borrador hasta que lo apruebes. También podés crearlos y editarlos ahí mismo (ver más abajo).

El agente también puede **armar workflows por vos** en el chat: busca componentes, valida y ensaya el grafo sin efectos, y te lo propone en una tarjeta con qué lo dispara, qué lee, qué escribe, a dónde envía y qué permisos pide. Nada corre hasta que lo aprobás, salvo en un chat en Automático. Si es un cambio sobre uno que ya corre, el actual sigue funcionando mientras decidís.

**Permisos al aprobar.** Si un workflow usa herramientas de un servidor MCP, las ves antes de activarlo. Al hacerlo puede usarlas sin preguntarte cada vez, porque corre solo. Ese permiso vale **solo para ese workflow**, no para el agente; para cortarlo, pausá el workflow o deshabilitá la herramienta en Ajustes › Servidores MCP.

**Un workflow que te pregunta.** Un paso puede pedirte que apruebes, completes datos, elijas una opción o corrijas un texto. Te llega un aviso y el run queda como **Te espera** en Ejecuciones: respondé desde la tarjeta que aparece en el chat del panel o desde la ventana de workflows; mientras tanto el avatar levanta la mano. Si no respondés en 24 horas (o el plazo del paso) vence sin aprobar nada.

**Elegir el modelo.** En un paso que consulta al modelo, la lista **Modelo** muestra lo que ofrece tu proveedor configurado; «El configurado» usa el de siempre.

**Un workflow que despierta solo.** Además del sondeo, un workflow puede empezar con un **webhook local** (un programa de tu máquina hace un POST a `127.0.0.1:47821` con el token del workflow, que generás en la ventana y se muestra una sola vez: copialo en ese momento) o con una **carpeta vigilada** (avisa cuando un archivo aparece, cambia o se borra dentro de las carpetas declaradas).

**Guías que traen los servidores.** Algunos servidores MCP publican *skills*: instrucciones de uso. La primera vez que Boetos quiera usar una, te muestra una tarjeta con el servidor y sus archivos; son texto de un tercero, así que aprobá solo las de servidores en los que confíes. Si el servidor la cambia, te vuelve a preguntar.

**Correo, archivos y web en un workflow.** Pedile a Boetos que conecte tu Gmail: usa el servidor oficial de Google, solo con permiso de lectura. La tarjeta te pide el **Client ID** y el **Client Secret** de un cliente OAuth tuyo: creá uno de tipo **Desktop app** con el [alta en modo personal](https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp&clientType=desktop&isAgent=true) de Google Cloud, dejando marcada la opción de agente de IA. Al aprobar se abre el navegador y tenés 5 minutos para iniciar sesión; si la sesión vence, pedile que la inicie otra vez. Con la herramienta `search_threads` habilitada, la plantilla **Aviso de correo nuevo** revisa cada 30 minutos y avisa por notificación y voz solo si llegaron correos nuevos. Los pasos de archivos solo trabajan dentro de las carpetas que el workflow declara; los de web, solo con los dominios que declara; y nada de eso se amplía sin que lo apruebes de nuevo.

**Para no repetirte.** Un workflow puede avisar como mucho una vez cada tanto, quedarse solo con lo que no había visto, comparar dos resultados o esperar a que algo termine. Hay plantillas para resumir lo que llega a una carpeta y para avisar lo que entra por el webhook local.

**Portapapeles y abrir cosas.** Un workflow puede leer o copiar al portapapeles y abrir una página o una aplicación, solo si lo declara en sus permisos (lo ves antes de aprobar). Lo copiado puede contener datos privados.

**Ver y editar workflows.** Abrí la ventana de workflows desde el panel, elegí uno de la lista y tocá **Editar**. Agregá pasos con **Agregar** (o Ctrl+K) buscando por nombre, arrastrá de un puerto a otro para conectar (Boetos rechaza lo que cerraría un ciclo y te dice por qué) y completá los parámetros en el panel lateral. Ejemplo: un sondeo que mide los correos sin leer, una condición que mira si hay más que antes y un aviso de escritorio. **Ensayar** corre todo en seco, sin efectos; podés fijar la salida de un paso y usar «Ejecutar hasta aquí» o «Reejecutar desde aquí». Cada guardado crea una versión nueva en borrador que tenés que aprobar, y si la edición amplía lo que el workflow puede leer, escribir o enviar, te pide confirmar. Cuando el agente propone cambios, **Ver cambios** muestra qué cambió y podés aprobar o rechazar.

**Cuando algo falla y topes.** En un run fallido, interrumpido o cancelado, **Reintentar desde el paso fallido** retoma sin repetir lo ya hecho (si no cambiaste el workflow). Debajo de la lista están los **topes globales** de disparos por hora y ejecuciones a la vez. Por seguridad, lo que escribe un modelo, una página o un archivo no puede elegir a qué ruta o dirección actúa un paso.

## 9. Proyectos

**Ajustes › Proyectos.** Un proyecto es una carpeta de trabajo. Registrá las carpetas que querés que Boetos pueda usar.

**Chats de proyecto.** Elegí el proyecto debajo del cuadro del chat, o usá **Nuevo chat en este proyecto** en la pestaña. En ese chat el agente lee el `AGENTS.md` de la carpeta y puede listar, buscar, leer, editar archivos y ejecutar comandos ahí. El nivel del chat decide cuándo te pide permiso: en **Semiautomático**, antes de escribir o ejecutar; en **Automático**, nunca. Los archivos no salen de la carpeta, pero **un comando puede hacer cualquier cosa en tu PC**.

Preguntale por un proyecto y te cuenta su **estado de git** y qué **archivos cambiaron** en los últimos 15 minutos. Solo mira: no cambia nada en la carpeta ni ejecuta herramientas en ella.

**Deshacer lo que cambió.** La respuesta que tocó archivos muestra cuáles; tocá uno para ver la diferencia y **Deshacer** para volver todo como estaba (después, **Rehacer**). Si cambiaste alguno después del agente, pregunta antes: podés dejar tus cambios o sobrescribirlos. No se deshace lo que un comando hizo fuera de la carpeta (red, bases de datos) ni en carpetas generadas como `node_modules` o `target`, y un archivo de más de 10 MB no se copia. Las copias se guardan hasta 30 días y 1 GB, y se borran con el chat. En el teléfono solo se ve la lista.

## 10. Memoria

**Memoria de chats.** Si querés recuperar algo que dijiste antes, podés preguntar «¿Recordás lo que te dije sobre el viaje?». La búsqueda por palabras funciona en la computadora sin descargar nada. **Ajustes › Memoria › Descargar y activar búsqueda por significado** agrega un modelo de unos 30 MB, que luego funciona sin conexión. Puede encontrar paráfrasis, pero no siempre encuentra el dato. En **Recuerdos consultados** podés ver de qué chat salió la coincidencia y su fecha; en la PC podés abrir el mensaje de origen. Desde el teléfono se abre el chat si está en la lista cargada.

En **Memoria**, debajo del campo de escritura, podés ver el resumen del comienzo cuando la charla es larga, o marcar **No usar este chat en otros**. Borrarlo elimina sus entradas de búsqueda y su resumen; las respuestas ya escritas se conservan. Si usás un proveedor de chat externo, los extractos y resúmenes solo se le envían si marcás el permiso en **Ajustes › Memoria**.

**Ajustes › Memoria.** Lo que Boetos recuerda entre conversaciones. Cada recuerdo tiene:

- una **categoría** (preferencia, dato, persona, proyecto, decisión, procedimiento, otro);
- una **vida**: al menos 30 días, o para siempre;
- **relaciones** con otros recuerdos (forman un grafo);
- el **chat de origen**, para ver de dónde salió.

Podés agregar, relacionar y borrar. Boetos también puede guardar, buscar y olvidar recuerdos por su cuenta cuando conviene.

## 11. Skills

**Ajustes › Skills.** Una skill es un texto con instrucciones reutilizables que Boetos suma a sus indicaciones. Podés crearlas vos; los agentes también pueden guardar skills nuevas, y te piden permiso según el nivel del chat. Una aprobada la usan todos los agentes, salvo que la asignes a un [perfil](#13-perfiles-de-modelo): entonces solo la usan los agentes con ese perfil. No ejecutan nada ni dan permisos.

Si el modelo arma mal una acción, Boetos le explica la falla y le da hasta dos intentos más. Cuando lo resuelve, guarda lo aprendido en una skill «Cómo usar …», y si vuelve a fallar mejora esa misma. El chat te avisa cuando lo hace; podés borrarla cuando quieras.

## 12. Servidores MCP

**Ajustes › Servidores MCP.** Conectá servidores del protocolo MCP para darle herramientas adicionales a los agentes. Vos decidís qué servidores usa el agente y qué herramientas están habilitadas, y podés revocarlo cuando quieras.

> **En Windows, un servidor local nuevo corre aislado:** solo ve su propia carpeta, el programa que lo ejecuta y las carpetas que vos permitas. Puede usar internet salvo que lo desactives, y nunca llega a los servicios de tu equipo (`localhost`). Los que agregaste antes de esta versión siguen **con tus permisos y sin aislamiento**: pueden leer y modificar tus archivos y usar internet, aunque sus herramientas digan otra cosa. Lo mismo pasa en macOS. Boetos controla cuándo se usa cada herramienta, no lo que el programa hace por dentro. Uno remoto recibe lo que el agente le envía.

**Cambiar el aislamiento.** En Ajustes › Servidores MCP, cada servidor local muestra «Aislado» o «Sin aislamiento». Desplegalo para permitirle internet y agregar carpetas: de solo lectura, o en las que también puede modificar y borrar. No podés permitir un disco entero, tu carpeta personal ni las del sistema. Guardar aplica los permisos nuevos y retira los que sacaste en el momento; el modo rige la próxima vez que se abra el servidor. Si uno aislado no responde, puede necesitar internet o la carpeta donde están sus propios archivos; si sigue sin funcionar, podés quitarle el aislamiento, pero ahí vuelve a correr con todos tus permisos.

### Pedirle al agente que cambie ajustes o agregue servidores

Podés decirle en el chat «poné el volumen más bajo», «cambiá a inglés» o «agregá el servidor de git». En Manual y Semiautomático te muestra una tarjeta que dice exactamente qué va a pasar; podés decidir varias en cualquier orden, incluso mientras sigue escribiendo. En Automático lo hace directo. Por ejemplo:

- cambiar el proveedor, el modelo o la dirección del chat, o el inicio con el sistema;
- **agregar o quitar un servidor MCP** (la tarjeta muestra el comando que se va a ejecutar o el dominio al que se conecta y, en uno local aislado, si usa internet y qué carpetas puede ver; te pide los valores secretos: no pasan por el modelo y se guardan en el almacén de claves del sistema), con una casilla «Dejar que el agente use este servidor»;
- **usar una herramienta MCP**: «Permitir esta vez», «Permitir siempre» o «Rechazar».

Si algo que aprobaste falla, la tarjeta dice «No se pudo aplicar» y el motivo, y el agente también se entera.

Los permisos «siempre» y las skills de servidores que aprobaste se ven y se revocan en **Ajustes › Servidores MCP › Permisos del agente**; si el servidor cambia la herramienta, el permiso deja de valer. El agente nunca toca tus claves, su propio nivel de aprobación, el borrado del historial ni los perfiles. Una tarjeta sin responder vence a las 24 horas o al cerrar Boetos. También podés agregar un servidor **remoto** (dirección https y token opcional) desde el mismo panel.

## 13. Perfiles de modelo

**Ajustes › Perfiles de modelo.** Un perfil agrupa proveedor, modelo y nivel de razonamiento, y le asignás servidores MCP y skills. Hay perfiles predefinidos y podés crear los tuyos, permanentes o temporales; para eso hace falta un modelo evaluado. En **Ajustes › Agentes** podés ponerle un perfil a cada agente: corre con el modelo y el nivel de ese perfil, y en Actividad ves con cuál corrió. El perfil tiene que ser del mismo proveedor que el chat; si no, o si su modelo dejó de estar certificado, el agente avisa y no llama a ningún modelo. El perfil también decide qué usa el agente: solo los servidores MCP asignados a él, y las skills asignadas a él más las que no asignaste a ninguno. Un agente sin perfil usa los servidores y skills del perfil **Rápido** (ahí quedan los servidores que agregás desde el chat). Un agente que Boetos crea hereda el perfil de quien lo creó. Ojo: si un agente puede delegar, el trabajo delegado usa las capacidades del que lo recibe.

## 14. Revisión de cambios

**Ajustes › Revisión de cambios** (opcional). Pegá un cambio de código (*diff*) y Boetos prepara un **resumen con riesgos y referencias** a las líneas. Podés valorar el resultado y exportar el caso. No hace falta para conversar.

## 15. Ajustes generales: inicio, tamaño, límites y sonidos

**Ajustes › General** (el ícono de encendido):

- **Iniciar Boetos con el sistema**: se abre al iniciar sesión, para tener el avatar y las automatizaciones a mano.
- **Tamaño del panel**: *Chico*, *Normal* o *Grande*; también arrastrando los bordes.
- **Límites de los agentes**: tiempo y tokens máximos por ejecución o respuesta.
- **Historial**: cuánta actividad terminada se conserva. Viene en *Conservar todo*. Si elegís una cantidad de días, antes de borrar ves cuánto se va y lo confirmás; después se repite una vez por día. No borra los mensajes de tus chats, los recuerdos, lo que está en curso ni la actividad de los chats fijados.
- **Sonidos**: interruptor general y **volumen**. Apagado, no suena nada (incluido el aviso de escucha). Se pueden desactivar si te molestan.

## 16. Privacidad y seguridad

- **Claves y tokens** (proveedor, voz, sesión de ChatGPT): se guardan **cifrados en el almacén de credenciales del sistema**; nunca se guardan en la base de datos ni vuelven a la pantalla. El agente no puede leerlos. Tené en cuenta que un servidor MCP local sin aislamiento es un programa que corre con tus permisos: dejalo aislado salvo que lo necesites.
- **Tus datos** (conversaciones, memoria, ajustes) viven en tu equipo. Con un motor de nube, lo que dictás o hablás se envía a ese proveedor; con motores locales, no sale de tu equipo.
- **Vos decidís cuánto**: cada chat tiene su [nivel de aprobación](#cuándo-te-pide-permiso), hay límites de tiempo y tokens, y todo queda en el registro de actividad.
- **Qué puede tocar un agente**: solo lo que le dan sus acciones, tus workflows y los servidores MCP que agregues. Los servidores locales corren [aislados en Windows; sin aislamiento, con tus permisos](#12-servidores-mcp).
- El registro de la app (`boetos.log`) no guarda secretos ni el contenido de tus conversaciones.

### Acceso desde el celular

En Ajustes > Celulares podés permitir que un teléfono tuyo chatee con Boetos. Viene apagado. La app para Android es el archivo `.apk` de la [página de versiones](https://github.com/estebanyofre/boetos/releases): descargalo en el teléfono (Android 11 o más nuevo), abrilo y permití instalar apps de ese origen. Usá la misma versión que en la PC. En ella podés dictar, escuchar las respuestas o conversar manos libres, contestar las preguntas del agente, cambiar el nivel y el proyecto del chat y aprobar lo que pide el agente.

- Para vincular: activá el acceso, tocá «Vincular un celular», leé el QR con la app y aceptá solo si el teléfono muestra el mismo número de 6 dígitos.
- Para un recordatorio, pedíselo al agente («avisame mañana a las 9 para ir al trámite»): suena en la computadora y en el teléfono. Si lo creás en la computadora, abrí la app antes de esa hora para que el teléfono lo tome. Los ves en **Actividad** (y en la app, debajo de los chats): ahí cancelás uno pendiente o descartás uno **perdido**, que es el que no se pudo avisar, por ejemplo porque la computadora estuvo apagada más de un día. Si suena atrasado, el aviso muestra la hora original.
- La app usa el tema que elijas en la computadora (colores y personaje); tocá «actualizar» si lo cambiaste con la app abierta.
- El teléfono ve los chats agrupados por proyecto y abre chats nuevos de uno. Debajo del título elegís el nivel de aprobación y el proyecto del chat.
- Puede aprobar o rechazar desde el teléfono las acciones del agente y las llamadas a herramientas. Lo que pide claves o cambia ajustes, servidores o permisos «siempre» se decide en la computadora.
- Cuidado con un chat en «Automático» desde el teléfono: nadie revisa lo que el agente hace, y si el chat tiene un proyecto, escribe archivos y ejecuta comandos ahí sin preguntar.
- En un chat en «Automático» no puede escribir.
- La computadora tiene que estar encendida y con Boetos abierto.
- La conexión va cifrada de punta a punta. Para encontrarse, usa los servidores públicos de iroh (n0), que ven direcciones IP y cantidad de datos, no el contenido.
- Si perdés el teléfono, tocá «Olvidar este celular».

## 17. Atajos y variables de entorno

| Acción | Windows | macOS |
|---|---|---|
| Abrir/ocultar el panel | `Ctrl+Mayús+Espacio` | `⌘+Mayús+Espacio` |
| Mover el avatar al centro | `Ctrl+Mayús+Alt+Espacio` | `⌘+Mayús+Alt+Espacio` |
| Push-to-talk (mantener) | `Ctrl+Mayús+M` | `⌘+Mayús+M` |

Se cambian en **Ajustes > General > Atajos de teclado**: tocá el atajo y apretá la combinación nueva, con Ctrl, Alt o ⌘/Windows, o una tecla de función (Escape cancela). El cambio rige al instante y se conserva; **Quitar** lo deja sin asignar y **De fábrica** vuelve al original. Si la combinación está ocupada o ya la usa otra acción, se avisa y sigue la anterior. Si al arrancar alguno no se pudo activar, el panel lo avisa.

Las variables `BOETOS_PANEL_SHORTCUT`, `BOETOS_MOVE_SHORTCUT` y `BOETOS_TALK_SHORTCUT` mandan sobre lo elegido en Ajustes, que lo indica. Otras variables: `BOETOS_LOG=error|warn|info|debug` (nivel del registro), `BOETOS_TRAY_ONLY=1` (arrancar con el avatar oculto), `BOETOS_LAZY_PANEL=1` (crear el panel al primer uso) y `BOETOS_DATA_DIR=<ruta>` (guardar los datos en otra carpeta).

## 18. Solución de problemas

| Síntoma | Qué hacer |
|---|---|
| «Todavía no elegiste un proveedor» | Completá Ajustes › Proveedor de conversación (familia, clave y modelo) |
| No se cargan los modelos | Revisá la clave y la dirección; si el proveedor no responde, escribí el modelo a mano |
| «La clave guardada es de otra dirección» | Cambió la dirección del proveedor. Volvé a la anterior o escribí la clave de la nueva en Ajustes › Proveedor de conversación |
| La voz no suena | Revisá Ajustes › Voz (motor y clave) y el volumen de tu equipo. Los sonidos del avatar se activan aparte, en Ajustes › General |
| El micrófono no funciona | Concedé el permiso de micrófono al sistema; probá otro motor de reconocimiento |
| La escucha activa no reacciona | Hablá cerca del micrófono, revisá la frase de activación y preferí un motor local |
| Un schedule «no hizo nada» | Revisá el cron y los próximos disparos; el resultado llega como chat nuevo y notificación (el registro usa hora **UTC**) |
| Un atajo no responde | Otra aplicación puede estar usando esa combinación: elegí otra en Ajustes > General |
| No arranca la segunda copia | Es normal: Boetos es de instancia única |
| Algo falla y querés reportarlo | Adjuntá el registro: `%LOCALAPPDATA%\app.boetos.desktop\logs\boetos.log` |

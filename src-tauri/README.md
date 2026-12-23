# Host de escritorio

`npm run dev` (Vite, puerto 1420) más `cargo run` desde `src-tauri/` cargan
`avatar.html` y `panel.html` en ventanas independientes. El atajo predeterminado del panel es
`Ctrl+Mayús+Espacio` en Windows y `⌘+Mayús+Espacio` en macOS. La bandeja
también abre el panel y la ventana de **Workflows** (ADR-0009: lista, lienzo y trazas; una sola
instancia, cerrarla la oculta y recuerda tamaño y posición) y permite mover el avatar. `BOETOS_PANEL_SHORTCUT` y
`BOETOS_TALK_SHORTCUT` (push-to-talk; por defecto `Ctrl+Mayús+M`), `BOETOS_MOVE_SHORTCUT` aceptan las combinaciones de Tauri; la segunda centra el
avatar en el monitor activo y por defecto es `Ctrl+Mayús+Alt+Espacio` en Windows
y `⌘+Mayús+Alt+Espacio` en macOS.

Para comparar los escenarios del prototipo: `BOETOS_LAZY_PANEL=1` difiere la
creación del panel al primer uso y `BOETOS_TRAY_ONLY=1` arranca con el avatar
oculto. Sólo para pruebas: `BOETOS_DATA_DIR=<ruta>` redirige el directorio de
datos de la app (base de tareas, ajustes, catálogo de modelos y posiciones del
avatar) a esa ruta, creándola si hace falta; sin ella se usa el directorio
de datos del sistema. Las credenciales siguen en el almacén del sistema
operativo y no se ven afectadas. Ejecutar la medición completa según
[Rendimiento](../Docs/PERFORMANCE.md).

Registro: `BOETOS_LOG=error|warn|info|debug` fija el nivel (por defecto `info`).
El archivo es `<datos>\logs\boetos.log`, con rotación de 5 × 2 MiB; recibe los
tiempos de arranque y de carga de páginas, los pánicos y los errores del
frontend (`client_log`, con tope de 60 entradas por minuto). Nunca registra
contenido de personas ni secretos. `BOETOS_DATA_DIR` también redirige el registro.

## Revisión con modelo y conversaciones: flujo del host

El host registra 51 comandos (contrato en `src/contract.rs`, tipos en
`src/shared/ipc.generated.ts`). Solo el avatar: `set_avatar_hit_mask`,
`begin_gesture`, `show_avatar_menu`. Compartidos por ambas ventanas:
`get_shell_snapshot` y `client_log`. `get_language` es del panel y de la ventana
de workflows, que lo vuelve a pedir con el evento `language_changed`. El resto es solo del panel:

- Shell y tareas: `set_demo_activity`, `hide_panel`, `start_task`, `retry_task`,
  `cancel_task`, `get_task`, `get_activity`, `subscribe_stream`,
  `unsubscribe_stream`.
- Revisión y credenciales: `get_settings`, `set_settings`, `prepare_review`,
  `discard_review_plan`, `credential_status`, `save_credential`,
  `delete_credential`.
- Conversaciones y valoraciones: `list_conversations`, `get_messages`,
  `create_conversation`, `append_message`, `delete_conversation`, `attach_task`,
  `save_feedback`, `get_feedback`, `preview_export_case`, `export_case`.
- Chat: `chat_get_config`, `chat_set_config`, `chat_list_models`, `chat_reply`,
  `chat_cancel` (por conversación).
- Orquestación: `orchestra_manage`, `orchestra_run_steps`.
- Topes y retención: `get_limits`, `set_limits`, `preview_retention`.
- MCP y skills: `mcp_manage`, `mcp_run`, `mcp_respond`, `skill_manage`.
- Perfiles y catálogo: `list_profiles`, `create_profile`, `update_profile`,
  `delete_profile`, `list_catalog`, `effective_catalog_items`,
  `assign_catalog_item`, `revoke_catalog_item`, `revoke_catalog_item_everywhere`.

Eventos del host: al panel, `task_activity`, `task_activity_resync`,
`conversation_message` y `orchestra_changed`; a ambas ventanas, `demo_activity` y
`window_visibility`; al avatar, `avatar_scale` y los cinco `gesture_*`
(`gesture_click`, `gesture_drag_started`, `gesture_hang_started`,
`gesture_released`, `gesture_cancelled`).

`orchestra_manage` y `orchestra_run_steps` llegaron sin permiso y el panel nativo
no podía usarlos; la corrección (`build.rs`, capability del panel y permisos
generados) está en el árbol de trabajo y falta repetir la prueba nativa (ver
[Estado de la implementación](../Docs/IMPLEMENTATION_STATUS.md)).

1. `set_settings` valida y guarda proveedor, endpoint, modelo, contexto, modo de
   salida, tope de completado e idioma en las preferencias del mismo
   `SqliteRepository` que usa `TaskService` (`language` y la sección `provider`;
   la sección `shell` no se toca). La clave se guarda aparte con
   `save_credential` bajo la referencia `provider_id`; nunca vuelve a la UI.
2. `prepare_review({ patch, objective? })` arma el cliente con la clave del SO,
   prepara el plan **sin red** y lo registra en RAM. Devuelve `ReviewPlanView`
   (destino exacto, manifiesto estructurado por grupo, omisiones, tokens
   estimados) y `task_input`, que el panel pasa opaco a `start_task` o
   `retry_task`.
3. `task_input` lleva `retry_key = "review:<sha256 del diff>"` y un objetivo que
   depende solo del diff («Resumen de diff: N archivos») o el que escribió el
   usuario. Repetir el mismo diff es `retry_task(task_id, task_input)` con un
   plan nuevo, aunque hayan cambiado los ajustes; otro diff da
   `retry_input_mismatch`.
4. `start_task` y `retry_task` solo aceptan payload nulo (simulador) o
   exactamente el de un plan vigente; cualquier otra cosa da `invalid_input`
   antes de crear la tarea. El plan es de un solo uso y caduca a los 10 min
   (máximo 4 pendientes).
5. Durante la revisión, `subscribe_stream` recibe el **borrador legible**
   proyectado (solo la extensión del texto ya mostrado, con `\n\n` entre
   llamadas); el JSON crudo del proveedor nunca sale del host. Cada intento
   informa `metadata` (proveedor, modelo, versión de prompt, tokens, latencias),
   también cuando falla. El `TaskResult` (resultado, referencias, validación,
   omisiones) se escribe con tipos tipados cuyo contrato está en
   `src/shared/ipc.generated.ts` (`ReviewOutputBody`, `ReviewGroupsBody`,
   `ReviewEmptyBody`, `ReviewReference`, `ReviewValidation`, `ReviewOmission`,
   entre otros). En revisiones divididas, `ReviewValidation.subtasks` registra
   el grupo autorizado y el resumen de cada subtarea ejecutada por el adaptador
   interno. El campo es opcional para leer el historial anterior. Véanse
   [alcance, cancelación y límites](../Docs/AGENT_PROTOCOL.md#adaptador-interno-de-revisión).
6. Cuando una tarea adherida con `attach_task` llega a un estado terminal, el host
   agrega un mensaje de rol `assistant` (resumen del resultado o el código de
   error) y emite `conversation_message` al panel. Si el host se pierde el evento
   terminal, se completa al arrancar y ante cada `task_activity_resync`
   (barrido de tareas adheridas terminadas), una sola vez por intento;
   un intento de una sesión anterior se reconoce porque la conversación ya
   tiene ese texto. `delete_conversation` con `delete_tasks` falla con `busy`
   si alguna tarea sigue activa.
7. Valoraciones (QUAL-06): `save_feedback` guarda o reemplaza la valoración de
   un intento (`up`/`down` con motivo opcional, máx. 1000 caracteres); queda
   local. `get_feedback` las lista por tarea, más viejas primero.
8. Catálogo de modelos (MODEL-01): el host lee `modelos.json` del directorio de
   datos (formato de `boetos_provider::catalog`, estricto: un archivo inválido
   se ignora entero) y lo expone en `AppSettingsView.evaluated_models` y
   `model_evaluated`. Un modelo sin certificación se puede configurar a mano,
   pero la UI nunca debe proponerlo como predeterminado.
9. Exportar un caso (QUAL-06): `preview_export_case` muestra los tres archivos
   que se copiarían (`diff.patch`, `expected.json` con omisiones y referencias
   verificables, `respuesta.json` con la respuesta confirmada como grabación y
   tokens de uso) y `export_case` los escribe sólo con `confirmed: true`, sólo
   en el directorio indicado, con `create_new` (nunca sobrescribe; si algo
   existe, `conflict`) y sin ninguna llamada de red. Nunca incluye credenciales
   ni metadatos completos.

Limitaciones conocidas:

- El mensaje de asistente de una conversación se deduplica por contenido entre
  sesiones: si dos intentos de la misma tarea terminan con un resumen idéntico y
  el host se pierde el evento terminal del segundo, el barrido de arranque no
  puede distinguirlos y podría no reponer ese mensaje.
- `append_message` solo crea mensajes de usuario; los del asistente son del host.
- `export_case` con `confirmed: false` devuelve lista vacía y no crea el
  directorio; la escritura usa `create_new`, de modo que un archivo que aparezca
  entre el chequeo y la escritura da `conflict` y puede dejar los archivos ya
  escritos de esa misma llamada (el chequeo previo cubre el caso normal).
- Las pruebas usan respuestas grabadas, el almacén de credenciales `mock` y
  repositorios en memoria o bases SQLite temporales; el cliente HTTP real solo
  se construye (nunca se llama).

## Avatar: hit-test por sondeo, tamaños y foco

- **Windows:** la ventana del avatar nunca cambia de forma (no hay
  `SetWindowRgn`): el render completo —brazos incluidos— siempre se pinta y no
  queda un rectángulo expuesto al arrastrar. Un hilo de sondeo a 30 Hz lee la
  posición del cursor y activa el click-through (`WS_EX_TRANSPARENT` vía
  `set_ignore_cursor_events`) cuando el cursor no está sobre la silueta
  declarada por la interfaz, con 4 px de histéresis para que el borde no
  parpadee. Durante un gesto la ventana siempre recibe el puntero. El sondeo es
  el mismo modelo de GiaAgents; no hay hooks globales. El tamaño se elige en la
  bandeja (25/50/75/100 %, 50 % por defecto, con la marca activa y persistido en
  la sección `shell` de las preferencias: `{"avatar_size_percent": 50}`). Al
  cambiar, el host redimensiona la ventana, ajusta la posición al monitor,
  persiste y emite `avatar_scale` ({percent, size}): la interfaz debe escalar el
  arte completo a ese lado lógico (base 256), sin recortes, y enviar la máscara
  de hits en las coordenadas lógicas de la ventana.
- **macOS:** el WebView del avatar se aloja en un `NSPanel` no activable. El
  host delega las zonas de alfa cero al compositor y solo valida la máscara
  cuando empieza el gesto. Un brillo no transparente fuera de la silueta
  puede interceptar un clic; no hay un monitor global para reinyectarlo. Se
  requiere validación gráfica con WKWebView para determinar el alcance efectivo
  del click-through y el comportamiento entre espacios, monitores y escalas.
- El controlador consulta posición, botón izquierdo y Escape durante el
  gesto, con una cadencia nominal basada en el monitor y muestras de velocidad
  limitadas a 60/s. La cadencia no está sincronizada con VSync; hay que medir el
  desfase y el consumo según el protocolo antes de aceptar la decisión.
- **Panel:** sin decoraciones del SO ni sombra nativa (`shadow(false)`): con
  sombra, Tao solo habilita el borde superior para redimensionar ventanas sin
  decoraciones. La cabecera web es la barra de título (arrastre por
  `data-tauri-drag-region`) e incluye el control para ocultarlo; el resto de
  los bordes redimensionan por el hit-test completo de Tao.

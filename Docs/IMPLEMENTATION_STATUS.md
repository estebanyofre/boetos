# Estado de la implementación

Actualizado el 2027-01-01, versión 1.1.0. Qué existe, qué se verificó y qué falta, por área. Cómo funciona cada cosa está en su documento ([índice](README.md)); acá no se repite.

**Cómo leerlo.** *Verificado* nombra la prueba que lo cubre: **Rust** (`cargo test --workspace --locked`), **unitarios** (`npm run test:unit`), **e2e** (`npm run test:e2e`, navegador con IPC simulado), **nativa** (`npm run test:native`, `test:native:workflows` y `test:native:chat`, la app real en Windows con un proveedor simulado) o **a mano**. Lo que no figura como verificado, no lo está.

**Falta en todas las áreas:** macOS (no hay equipo), un proveedor de modelos real y un lector de pantalla (Narrador, VoiceOver).

## Por área

| Área | Existe | Verificado | Falta |
|---|---|---|---|
| Ventanas, bandeja y atajos | Avatar no activable, panel, workflows, bienvenida, bandeja, atajos globales, instancia única, inicio con el sistema, tamaño del panel | Nativa: arranque, también con la sesión de Windows bloqueada, y atajo global. A mano: gesto, tamaños y dos monitores ([registros](registros/2026-12-18-fase-0-windows-gesto.md)) | foco del panel, intermitente en corridas viejas; inicio con el sistema desde una instalación real; los menús en inglés, a mano y en macOS, igual que las tarjetas de aprobación |
| Avatar y temas | Cinco personajes integrados, temas propios, efectos, sonidos y señales de escucha, herramienta y espera | Rust, e2e | Carpeta de temas y silueta de clic en la app real; firma y distribución de temas |
| Chat | Streaming, varios chats en paralelo, fijados, Markdown, diagramas, audio por mensaje, errores claros | Unitarios, e2e; nativa: respuesta extensa y chat de 200 mensajes, con tiempos ([registro](registros/2026-12-23-fluidez-chat-windows.md)) | Diagramas en la app real; el prompt no le cuenta al modelo que puede dibujarlos |
| Historial de chats (TK #200) | Copiar mensajes y código, renombrar, buscar con FTS5 y saltar al mensaje, exportar Markdown y paginar el listado | Rust (índice, migración y renombrado), unitarios de exportación y e2e con 1.000 chats sintéticos | Diálogo y portapapeles nativos, lector de pantalla y fluidez en la app real |
| Respuestas incompletas y versiones (TK #201) | Persistencia de detenidas y fallidas y de posibles efectos en SQLite; mismo estado en Android; reintento y regeneración en el panel, solo de texto si ya pudo haber efectos | Rust con proveedor loopback, unitarios de estado, e2e con IPC simulado | Reinicio real, corte de red y recordatorio al regenerar; Android vinculado y voz real |
| Atajos desde Ajustes (TK #202) | Ver y cambiar los tres atajos globales, quitarlos o volver al de fábrica; aviso si el sistema no los da | Rust con un registro simulado, unitarios de la captura y e2e con IPC simulado | Registro real en Windows y macOS, atajo ocupado por otro programa, reinicio y push-to-talk mantenido |
| Deshacer en archivos del proyecto (TK #209) | Lista y diferencias en la respuesta, deshacer y rehacer con aviso de conflictos; en el teléfono, la lista | Rust de las copias y del host, e2e con IPC simulado | Carpeta real en Windows y macOS, comando que borra, cierre durante la restauración, proyectos grandes y teléfono |
| Imágenes en el chat (TK #208) | Pegar, arrastrar, adjuntar y capturar desde el panel; el agente pide la captura; fotos desde el teléfono; aviso de modelo sin visión | Rust de limpieza, formatos por proveedor y reenvío; e2e con IPC simulado | Proveedores reales, arrastre en la app real y teléfono |
| Revisor de riesgos (TK #217) | Reglas fijas, contenido externo, modelo aparte y registro en Ajustes | 48 casos grabados, orquestador con modelo falso y e2e | Proveedor real y una semana de uso para medir frenos de más |
| Objetivos (TK #210) | Bucle con comprobación por comando o modelo, topes, pausa y control desde panel y teléfono | Orquestador con modelo falso, respuestas del comprobador y e2e | Proveedor real y pasos manuales |
| Resumen de la mañana (TK #211) | Horario, fuentes locales, tarjetas, reacciones y aviso discreto | Pruebas con modelo falso y e2e en dos idiomas | Proveedor real, pasos manuales y cinco días de uso |
| Lecciones de chats (TK #212) | Aprender de un chat, repaso opcional, versiones, edición y archivado | SQLite, modelo falso, respuestas grabadas y e2e | Proveedor real y pasos manuales; propuesta de fusión |
| Componentes en el chat (TK #213) | Gráficos, tablas ordenables, comparaciones y formularios declarativos, en panel y teléfono | Unitarios y e2e | Proveedor real, Narrador y teléfono real |
| Interrumpir hablando (TK #219) | Callar con auriculares, audio previo, aviso de dónde se cortó y lectura por frases | Unitarios con audio falso y e2e | Micrófono real, auriculares, parlantes y tiempos medidos |
| Cámara y lugares en el teléfono (TK #215) | Sacar una foto para el chat; recordatorios al llegar o salir, solo en el teléfono | Unitarios y compilación del APK | Teléfono real, reinicio y batería |
| Usar la PC (TK #207) | Mirar, hacer clic y escribir en programas autorizados, con señal, cortes y registro (Windows) | Unitarios, orquestador y una ventana real | Proveedor real, Bloc de notas, escalas y dos monitores |
| Descubrir qué automatizar (TK #206) | Observación opcional, cifrada, detección local y propuesta escrita en el chat (Windows) | Unitarios y e2e | Tres días de uso real, CPU/memoria y proveedor real |
| Contactos entre personas (TK #214) | Vínculo con código, permisos por contacto, mensajes y horarios aprobados | Dos extremos reales en loopback y e2e | Dos PC reales por Internet y proveedor real |
| Navegador e inicio de sesión (TK #216) | Edge con perfil propio, claves en el almacén del SO atadas al origen (Windows) | Unitarios, Edge real sin ventana y e2e | Sitios reales y proveedor real |
| Proveedores | OpenAI y compatibles, Anthropic, Gemini, Ollama y cuenta de ChatGPT | Rust, con servidores falsos | Cuenta de ChatGPT real; ningún modelo certificado en el catálogo |
| Agentes y acciones | Principal y subagentes, delegación, correcciones y skills aprendidas, preguntas a la persona, cancelación en cascada, agentes temporales, resultados con esquema y fuentes citadas | Rust, con un modelo falso y golden sets grabados; e2e | Evaluación de los dos tipos de resultado con proveedor real; prueba visual de las etapas del avatar. Que no queden procesos al cancelar o salir con un servidor MCP lento |
| Aprobaciones | Tres niveles por chat y por automatización, varias tarjetas a la vez, permisos «siempre» revocables | Rust: tabla completa; e2e; nativa: una tarjeta que sale bien y otra que falla, en inglés | Tarjetas de servidores MCP y de workflows en la app real; evaluación con proveedor real, porque cambiaron las indicaciones al agente |
| Web en el chat | Lectura pública, búsqueda con SearXNG propio optativo, aprobación según el nivel y fuentes leídas en panel y teléfono ([ADR-0029](adr/0029-buscar-y-leer-la-web.md)) | Rust y e2e con servicios simulados | Instancia real, proveedor real antes de publicar y verificación en teléfono físico |
| Topes, consumo y retención | Tiempo y tokens por ejecución y respuesta, repeticiones, borrado con vista previa | Rust, e2e | Borrado sobre una copia de datos reales; costo en dinero, fuera de alcance |
| Automatizaciones | Schedules con cron y hooks, con su nivel | Rust, e2e | Suspensión del equipo a mano |
| Workflows | Motor, planificador, editor, trazas, pausas, webhook, carpeta vigilada, archivos, web, MCP, portapapeles y propuestas del agente ([Workflows](WORKFLOWS.md)) | Rust, unitarios, e2e; nativa: la ventana abre, carga, se oculta y recuerda su geometría | Un run en vivo, webhook, carpeta y portapapeles reales; escalas 100/150/200 %; teclado completo en el lienzo |
| Servidores MCP | Locales y remotos, inicio de sesión, skills publicadas, permisos por herramienta; locales aislados en Windows ([ADR-0016](adr/0016-aislamiento-de-servidores-mcp-locales.md)) | Rust, con servidores de prueba por stdio y HTTP; `npx` y `uvx` reales aislados, aparte y descargando paquetes; nativa: alta, carpetas y baja en la app real, con `uvx` real ([registro](registros/2026-12-27-aislamiento-mcp-windows.md)) | Aislamiento en macOS (hoy, modo de confianza). Tarjetas de aprobación de servidores en la app real. Servidores reales, incluido el correo de Google |
| Memoria | Recuerdos del agente con categorías y relaciones. Búsqueda entre chats por palabras y modelo local opcional por significado, resumen de chats largos, exclusión y fuentes visibles ([ADR-0030](adr/0030-memoria-local-de-chats.md)) | Rust, e2e, sonda local de modelos ES/EN | Exportar e importar recuerdos; mediciones nativas con el modelo y validación manual en ambas plataformas |
| Skills propias | Crear, aprobar y borrar; las aprobadas llegan a todos los agentes o, si se asignan, a los de ese perfil | Rust, e2e | Editar |
| Proyectos | Carpetas registradas, estado de git y archivos recientes; chats de proyecto con `AGENTS.md`, archivos y comandos ([ADR-0019](adr/0019-chats-de-proyecto.md)) | Rust, e2e; a mano con el proveedor real (leer y editar en la carpeta) | - |
| Voz | Dictado, escucha activa (también con el panel oculto), push-to-talk, respuestas habladas; motores de OpenAI, Gemini, whisper.cpp, faster-whisper, Windows y Web Speech | Rust; e2e con micrófono falso; whisper.cpp y faster-whisper con audio real; nativa: 6 minutos de escucha con micrófono simulado; a mano: respuestas y avisos hablados | Escucha continua con voz real en uso prolongado; el reconocedor de Windows con un idioma instalado; latencias; voz en streaming |
| Revisión de cambios | Preparación, validación, reparación, división en grupos, valoraciones y exportación | Rust; evaluación grabada (30 casos); nativa de punta a punta ([registro](registros/2026-12-18-fase-1-windows.md)) | Primera evaluación con proveedor real y su línea base |
| Perfiles de modelo | Alta, edición, asignaciones y ejecución: cada agente corre con el modelo y el nivel de su perfil y alcanza solo sus servidores MCP y skills | Rust contra servidor falso, e2e | Que el catálogo certifique niveles bajo y alto; proveedor distinto del chat; prueba con proveedor real |
| Conectores y paquetes de terceros | Enviar o invitar con una herramienta MCP pide aprobación siempre ([ADR-0017](adr/0017-conectores-por-mcp-y-envio-con-aprobacion.md)); paquetes, solo el dominio en memoria | Rust | Alta de Gmail y Calendar, envío de correo, prueba con cuentas reales y distribución |
| Acceso desde el celular | Lado PC (vinculación por QR, túnel cifrado, olvido, chat) y app Android en [mobile](../mobile/README.md): vincular, chats por proyecto, nivel y proyecto del chat, tarjetas decididas desde el teléfono, Markdown, herramientas y preguntas, huella o PIN, dictado, lectura y manos libres ([ADR-0018](adr/0018-acceso-desde-el-celular.md), [ADR-0020](adr/0020-el-telefono-decide-y-usa-los-niveles.md)) | Rust y unitarios; e2e de la pestaña; a mano en un Motorola Edge 60 Fusion: vincular, chatear con datos móviles, cambiar de red y reconectar tras reiniciar la PC; con la app nueva: lista por proyectos, fichas de nivel y proyecto, tarjetas decididas desde el teléfono; el 29-12-2026: conexión con datos móviles **directa** (con Wi-Fi se la vio por relay), cancelar una respuesta, olvidar desde la PC con su aviso y vuelta al QR, el tema de la PC en la app al cambiarlo ([ADR-0021](adr/0021-el-telefono-usa-el-tema-de-la-pc.md)) y un recordatorio sonando en la PC y en el teléfono con la app cerrada, también tras reiniciarlo ([ADR-0022](adr/0022-recordatorios-con-alarma-en-el-telefono.md)). Los recordatorios pendientes y perdidos se ven, cancelan y descartan desde Actividad y desde la app (TK #199, sin probar a mano) | Sin verificar a mano: voz, preguntas y manos libres; avisos (TK #164), Google Play, firma con llave propia e iOS |
| Borradores y envíos del teléfono | Borrador por chat en memoria, retorno al mismo chat tras desbloquear y envíos independientes de la vista. La PC crea el chat con su configuración en una transacción y deduplica los reintentos ([ADR-0023](adr/0023-envios-del-telefono-sin-duplicados.md)) | Unitarios de estado del teléfono y pruebas de persistencia en Rust | Escenarios manuales con Android y una PC vinculada (TK #192) |
| Actividad y páginas en el teléfono | Indica y detiene respuestas en curso, chats por actividad, mensajes y chats por páginas y lecturas por inactividad ([ADR-0024](adr/0024-actividad-y-paginas-para-el-telefono.md)) | Rust (enlace lento, enlace muerto, páginas, orden, versiones anteriores) y unitarios del teléfono | Android con la PC vinculada y red limitada; tiempos antes y después (TK #193 y #194) |
| Privacidad del teléfono en segundo plano | Miniatura protegida en «apps recientes» y sesión de chat bloqueada al vencer un minuto en segundo plano; se descarta el historial de la vista y se conservan aparte los borradores ([Móvil](MOBILE.md#seguridad-y-límites)) | Unitarios de plazo, borradores y respuestas tardías | Miniatura, capturas y vuelta antes/después del plazo en Android 11/12 y 13+ (TK #191) |
| Instalador | MSI y NSIS con `scripts/build-installer.ps1`; al subir un tag `vX.Y.Z`, [release.yml](../.github/workflows/release.yml) los deja en un release en borrador (solo Windows) | Unitarios: el tag coincide con la versión. A mano: NSIS instalado y desinstalado en un directorio limpio, en una versión anterior | Primera corrida de `release.yml` en GitHub, MSI en un equipo limpio, actualización sobre una versión previa, firma e instalador de macOS |
| CI | Windows y macOS: tipos, unitarios, documentos, Rust, evaluaciones grabadas, e2e (Windows) y auditoría de dependencias | Los mismos comandos, en local y en GitHub; cobertura en Codecov | Que sea un check obligatorio de los PR |
| Rendimiento | Benchmarks y scripts de medición | Valores de [referencia](registros/2026-12-18-fase-0-referencias.md) de pasadas cortas | Presupuestos acordados y mediciones repetidas |

## Por fase

Los criterios de salida están en el [Plan de desarrollo](DEVELOPMENT_PLAN.md). Hay trabajo de las fases 3 a 5 hecho antes de cerrar la 2.

| Fase | Estado | Para cerrarla |
|---|---|---|
| 0. Prototipo visual | Parcial | Mediciones completas, macOS, aceptar ADR-0001 |
| 1. Flujo vertical | Cerrada en Windows | Repetir en macOS |
| 2. MVP instalable | En curso | Evaluación con proveedor real, instalador firmado y probado en un equipo limpio, presupuestos |
| 3. Voz y modelos | En curso | Mediciones con equipos reales y un modelo certificado por idioma |
| 4. Delegación supervisada | En curso | Resultados estructurados con su golden set |
| 5. Perfiles y catálogo | En curso | Modelos certificados con niveles de razonamiento y prueba con proveedor real |
| 6. Conectores | Candado de envío | Alta de correo y calendario, envío y cuentas reales |
| 7. Ecosistema | Solo dominio | Distribución, firma y prueba con terceros |

## Limitaciones conocidas

- **Panel en blanco tras un cierre forzado.** Si la app se mata, el primer arranque puede quedar sin contenido porque WebView2 se engancha al proceso que muere; el siguiente sale bien.
- **Las grabaciones del golden set están escritas a mano:** miden preparación, validación y reparación, no la calidad de un modelo.
- **Actualizar desde una versión con trabajos de terminal** borra ese historial sin forma de recuperarlo (TK #93); los workflows que lo usaban quedan en pausa y explican el motivo.
- **Los servidores MCP locales solo están aislados en Windows.** En macOS corren en modo de confianza, igual que los guardados antes del aislamiento, hasta que la persona los cambie en Ajustes › Servidores MCP. Aislado, un servidor de Node que abre otro programa y lee su salida por un pipe se cuelga: para esos casos queda el modo de confianza ([ADR-0016](adr/0016-aislamiento-de-servidores-mcp-locales.md)).

## Diferencias entre la especificación y la implementación

En cada una hace falta decidir si se cambia el código o el documento.

| Documento | Dice | Implementación |
|---|---|---|
| [Movimiento](MOTION.md), [Catálogo de animaciones](ANIMATION_CATALOG.md), UX-03 | `success_soft` se dispara con `completed` con advertencias | Solo lo dispara la simulación: el host proyecta las tareas reales sin `warnings`. |
| Catálogo de animaciones | El tecleo de `executing` sigue la llegada real de fragmentos | El avatar solo recibe estado y etapa. |
| Movimiento | Tokens `spring.snappy` y entrada `attention`; reposo configurable o «modo silencioso» | Solo existe `spring.gentle`; el reposo llega a los 5 minutos fijos y no hay modo silencioso. |
| Movimiento, UX-05 | Menú contextual con «ajustes»; el atajo mueve a esquinas o al centro; el personaje queda con al menos el 60 % visible | El menú no tiene ajustes; el atajo solo centra; la ventana queda siempre completa dentro del área útil. |
| Catálogo de animaciones | `character.json` con segmentos y entradas por animación | Los personajes son [temas](ANIMATION_CATALOG.md#temas-de-personaje) (`theme.json` + `character.svg`). |
| [Rendimiento](PERFORMANCE.md), PERF-02 | El CI controla bundle, benchmarks y arranque | Solo mide el bundle, y solo informa. |
| [Arquitectura](ARCHITECTURE.md), TASK-02 | Límites de tiempo configurables | Los de revisión se fijan por código; los de los agentes, en Ajustes › General. |
| [Seguridad](SECURITY_MODEL.md) | Vista previa antes de enviar | Solo en la revisión: el chat, los subagentes y las automatizaciones envían sin vista previa. |
| [Seguridad](SECURITY_MODEL.md#antes-de-integrar-acciones-o-agentes-externos) | Si no puede comprobarse el alcance efectivo en una plataforma, no habilitar esa acción allí | Los servidores MCP locales están habilitados en macOS y en modo de confianza, con su alcance dicho a la persona. Decidir si alcanza. |

## Versiones mayores no adoptadas

`@types/node` se mantiene en 24.x para que TypeScript valide las API del Node fijado en [`.node-version`](../.node-version): los tipos más nuevos darían por disponibles API que ese Node no ofrece.

## Decisiones que necesita el proyecto

1. **Equipo macOS** para probar la parte gráfica y medir.
2. **Primera evaluación con proveedor real:** requiere una clave y aceptar el gasto.
3. **Activar el CI:** subir una rama, comprobar que pasa y habilitarlo.
4. **Firma de código:** certificado en Windows; firma y notarización en macOS.
5. **Presupuestos de PERF-02**, a partir de mediciones repetidas.

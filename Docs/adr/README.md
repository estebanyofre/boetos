# Registro de decisiones (ADR)

Cada ADR documenta una decisión costosa de revertir: contexto, opciones, decisión, consecuencias y cómo se validará. Estados: **Propuesta**, **Aceptada**, **Reemplazada por ADR-XXXX**, **Descartada**. Un ADR aceptado no se edita en lo sustancial; se reemplaza con uno nuevo.

| ADR | Título | Estado | Se decide en |
|---|---|---|---|
| [0001](0001-shell-de-escritorio.md) | Shell de escritorio: Tauri 2 frente a Slint | Propuesta | Fase 0 |
| [0002](0002-motor-de-animacion-del-avatar.md) | Motor de animación del avatar | Aceptada | Fase 0 |
| [0003](0003-acceso-a-sqlite.md) | Acceso a SQLite y modelo de escritura | Aceptada | Fase 1 |
| [0004](0004-componentes-intercambiables.md) | Componentes externos detrás de puertas intercambiables (strategy) | Aceptada | TK #1 |
| [0005](0005-whisper-local.md) | Reconocimiento de voz local con whisper.cpp como proceso aparte | Aceptada | TK #1 |
| [0006](0006-temas-de-personaje.md) | Temas de personaje como carpetas de datos | Aceptada | TK #31 |
| [0007](0007-agente-ajustes-y-mcp.md) | El agente cambia ajustes y usa MCP con aprobación de la persona | Aceptada; qué pide permiso, reemplazado por ADR-0013, y el modo de confianza de los servidores locales, por ADR-0016 | TK #48 a #51 |
| [0008](0008-workflows.md) | Workflows como grafos acíclicos de componentes versionados | Propuesta | TK #53 a #58 |
| [0009](0009-editor-visual-de-workflows.md) | Editor visual de workflows: `@xyflow/svelte` y `elkjs` | Propuesta | TK #57 y #58 |
| [0010](0010-cuenta-de-chatgpt.md) | Usar los modelos de OpenAI con la cuenta de ChatGPT | Propuesta | TK #25 |
| [0011](0011-inicio-de-sesion-mcp.md) | Inicio de sesión OAuth en servidores MCP remotos | Propuesta | TK #88 |
| [0012](0012-skills-de-servidores-mcp.md) | Skills publicadas por servidores MCP | Propuesta | TK #86 |
| [0013](0013-niveles-de-aprobacion.md) | Tres niveles de aprobación por chat | Aceptada; reemplazado en parte por ADR-0014 (clave del chat) y ADR-0015 (sin la persona delante) | TK #94 |
| [0014](0014-claves-atadas-a-su-destino.md) | Claves atadas a su destino y que no se vuelven a ver | Aceptada | TK #100 |
| [0015](0015-cambios-sin-la-persona-delante.md) | Lo que cambia la app sin la persona delante siempre deja una tarjeta | Aceptada | TK #120 |
| [0016](0016-aislamiento-de-servidores-mcp-locales.md) | Servidores MCP locales aislados en Windows con un AppContainer por servidor | Aceptada | TK #145 |
| [0017](0017-conectores-por-mcp-y-envio-con-aprobacion.md) | Correo y calendario por MCP; enviar o invitar siempre pregunta | Propuesta | TK #149 |
| [0018](0018-acceso-desde-el-celular.md) | Acceso desde el celular por iroh, con vinculación por QR | Aceptada; reemplazado en parte por ADR-0020 | TK #159 a #161 |
| [0019](0019-chats-de-proyecto.md) | Chats de proyecto, con archivos y comandos en su carpeta | Aceptada | TK #165 |
| [0020](0020-el-telefono-decide-y-usa-los-niveles.md) | El teléfono decide tarjetas y usa los tres niveles | Aceptada | TK #166 |
| [0021](0021-el-telefono-usa-el-tema-de-la-pc.md) | El teléfono usa el tema elegido en la PC | Aceptada | TK #179 |
| [0022](0022-recordatorios-con-alarma-en-el-telefono.md) | Recordatorios con alarma local en el teléfono | Aceptada | TK #182 |
| [0023](0023-envios-del-telefono-sin-duplicados.md) | Reintentos de envío del teléfono sin mensajes duplicados | Propuesta | TK #192 |
| [0024](0024-actividad-y-paginas-para-el-telefono.md) | El teléfono ve quién está respondiendo y lee por páginas | Propuesta |
| [0025](0025-ver-y-cancelar-recordatorios.md) | Ver y cancelar recordatorios desde el panel y el teléfono | Propuesta |
| [0026](0026-reservas-durables-de-tokens-de-workflows.md) | Reservas durables de tokens para llamadas de workflows | Propuesta | TK #203 |
| [0027](0027-deshacer-cambios-del-agente-en-archivos.md) | Deshacer los cambios del agente en archivos con copias propias | Propuesta | TK #209 |
| [0028](0028-imagenes-en-el-chat.md) | Imágenes en el chat como archivos por conversación | Propuesta | TK #208 |
| [0029](0029-buscar-y-leer-la-web.md) | Buscar con SearXNG y leer páginas públicas | Propuesta | TK #220 |
| [0030](0030-memoria-local-de-chats.md) | Memoria local de chats | Propuesta | TK #218 |
| [0031](0031-revisor-de-riesgos.md) | Revisor de riesgos para el nivel Automático | Propuesta | TK #217 |
| [0032](0032-objetivos-que-siguen-solos.md) | Objetivos que siguen hasta cumplirse | Propuesta | TK #210 |
| [0033](0033-resumen-de-la-manana.md) | Resumen de la mañana | Propuesta | TK #211 |
| [0034](0034-lecciones-de-los-chats.md) | Lecciones aprendidas de los chats | Propuesta | TK #212 |
| [0035](0035-componentes-declarativos-en-el-chat.md) | Componentes declarativos en el chat | Propuesta | TK #213 |
| [0036](0036-interrumpir-hablando.md) | Interrumpir hablando | Propuesta | TK #219 |
| [0037](0037-lugares-y-camara-en-el-telefono.md) | Lugares y cámara en el teléfono | Propuesta | TK #215 |
| [0038](0038-usar-la-pc.md) | Usar la PC con clic y teclado | Propuesta | TK #207 |
| [0039](0039-descubrir-que-automatizar.md) | Descubrir qué automatizar | Propuesta | TK #206 |
| [0040](0040-contactos-entre-personas.md) | Contactos entre personas | Propuesta | TK #214 |
| [0041](0041-navegador-controlado-y-claves.md) | Navegador controlado e inicio de sesión | Propuesta | TK #216 |

Plantilla: copiar un ADR existente, numerar de forma consecutiva y añadirlo a esta tabla.

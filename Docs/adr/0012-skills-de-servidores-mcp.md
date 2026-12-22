# ADR-0012: Skills publicadas por servidores MCP

- Estado: Propuesta
- Se decide en: TK #86

## Contexto

La extensión `io.modelcontextprotocol/skills` deja que un servidor publique instrucciones de uso junto con sus herramientas. Requiere la revisión `2026-07-28`, sin negociación inicial. Ese texto lo escribe un tercero y llega al modelo, así que puede intentar dirigirlo.

## Decisión

- El cliente es de doble época: sondea `server/discover` y, ante cualquier respuesta que no sea de la revisión nueva, usa `initialize`.
- Solo se leen skills de servidores asignados al agente. Listar no descarga archivos.
- La persona aprueba cada skill, identificada por (servidor, URI), atada al manifiesto completo de huellas y tamaños. Cada lectura se comprueba contra él; si cambia, se vuelve a pedir.
- El contenido llega marcado como externo. No concede permisos (`allowed-tools` se ignora) ni ejecuta código.
- No se admiten skills sin manifiesto (`dynamic`).
- Las `instructions` del servidor se guardan al descubrirlo y se muestran marcadas como externas.

## Consecuencias

- La huella prueba que se lee lo anunciado, no que sea seguro: un texto aprobado puede influir en lo que el agente proponga. Las acciones con efecto siguen pidiendo su permiso.
- Límites: cada archivo tiene que entrar en una respuesta de 1 MiB (la especificación pide admitir hasta 16 MiB por skill) y al modelo se le entrega como máximo lo que admite una skill propia. No se usa `resources/directory/read` ni se guarda caché.
- El contenido no se persiste: una skill no sobrevive a la baja del servidor, y sus aprobaciones se borran con él.
- `x-mcp-header` se copia a cabeceras en las llamadas con descriptor conocido; las anotaciones inválidas se ignoran en vez de excluir la herramienta.

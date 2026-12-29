# ADR-0019: Chats de proyecto, con archivos y comandos en su carpeta

- Estado: Aceptada
- Se decide en: TK #165

## Contexto

Boetos solo miraba las carpetas registradas (estado de git y archivos recientes). La persona quiere vincular un chat a un proyecto y que el agente trabaje en él: que lea sus instrucciones, busque, edite y ejecute.

## Opciones

1. Solo leer.
2. Leer y editar.
3. Leer, editar y ejecutar comandos.

## Decisión

Opción 3, elegida por la persona.

- Un chat pertenece a lo sumo a un proyecto; lo cambia solo la persona.
- En un chat con proyecto el agente recibe el `AGENTS.md` (o `agent.md`) de la carpeta y las acciones `list_files`, `search_files`, `read_file`, `write_file`, `edit_file` y `run_command`. Fuera de esos chats no existen: tampoco en subagentes, horarios ni workflows.
- **Los archivos quedan confinados a la carpeta:** se rechazan rutas absolutas, `..`, flujos de NTFS y enlaces que salgan de ella.
- **Los comandos no quedan confinados.** Arrancan en la carpeta, pero hacen todo lo que puede hacer la persona. Tienen tope de tiempo y de salida, y al vencer se termina el árbol de procesos.
- Rigen los niveles de [ADR-0013](0013-niveles-de-aprobacion.md): leer es lectura; escribir y ejecutar son escritura. Ninguna ofrece «Permitir siempre», y una tarjeta vence si el chat cambia de proyecto.

## Consecuencias

- En «Automático», un texto malicioso del repositorio (incluido su `AGENTS.md`) puede hacer que el agente ejecute comandos sin que nadie los revise.
- El contenido de los archivos que el agente lee viaja al proveedor del modelo.
- Si más adelante hace falta confinar los comandos, el AppContainer de [ADR-0016](0016-aislamiento-de-servidores-mcp-locales.md) es el candidato.

## Validación

Pruebas del confinamiento de rutas, del corte por tiempo y de un chat de proyecto que no escribe sin permiso. Probado a mano por la persona el 29-12-2026 con el proveedor real: un chat de proyecto leyendo o editando archivos de la carpeta.

# ADR-0027: Deshacer los cambios del agente en archivos con copias propias

- Estado: Propuesta
- Se decide en: TK #209

## Contexto

En un chat de proyecto ([ADR-0019](0019-chats-de-proyecto.md)) el agente escribe archivos y
ejecuta comandos. Sin git no había vuelta atrás, lo que empuja a no usar los niveles menos
restrictivos.

## Decisión

**Copias propias, direccionadas por hash**, en `<datos>\undo\`: `objects/` guarda cada contenido
una vez, `sets/` un manifiesto por respuesta y `pending/` lo anotado antes de actuar. No dependen
de git ni de la base: restaurar no necesita migración y la carpeta se puede borrar entera.

- Antes de `write_file` y `edit_file` se copia lo que se va a tocar y las carpetas que no existen.
  Antes de `run_command` se copia la carpeta y después se compara. Si la copia o el diario no se
  pueden guardar, la acción no se hace.
- Nunca se lee ni se escribe en `.git`, ni a través de enlaces o junctions. No se miran las
  carpetas generadas que tampoco recorre la búsqueda (`node_modules`, `target`, `dist`, `build`,
  `.venv`, `Library`, `__pycache__`).
- Topes: 1 GB y 30 días; 10 MB por archivo y 200 MB por carpeta antes de un comando. Lo que no
  entra se anota sin contenido: se ve que cambió y no se puede recuperar.
- Deshacer compara con lo que dejó el agente. Si la persona cambió algo después, no toca nada
  hasta que elija dejar sus cambios o sobrescribir. Repetir una restauración cortada la completa.
- La respuesta guarda un bloque `boetos-files` con la lista de archivos, escrito por el
  anfitrión. El panel pide el estado y las diferencias; el teléfono muestra solo la lista, sin
  ampliar lo que puede pedir.
- **Solo la persona, desde el panel**, deshace o rehace: ni el agente ni el teléfono.
- Borrar un chat borra sus copias.

## Alternativas

- **Repositorio git paralelo:** resuelve diferencias y deduplicación, pero exige git instalado y
  convive mal con repositorios anidados y archivos ignorados.
- **Tablas en SQLite:** agrega contenido binario a la base de la app y una migración sin mejorar
  la restauración.
- **Vigilar el sistema de archivos durante el comando:** no da el contenido anterior.

## Consecuencias

- El primer comando después de abrir la app lee toda la carpeta; los siguientes solo lo que
  cambió.
- Los efectos fuera de la carpeta (red, bases de datos, otros directorios) no se deshacen, y la
  tarjeta y la respuesta lo dicen.
- En nivel Automático no hay pausa previa: lo que no tuvo copia se informa en la respuesta.
- Las copias guardan contenido de los proyectos en el directorio de datos, sin cifrar.

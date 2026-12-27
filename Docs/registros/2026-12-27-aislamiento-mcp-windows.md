# Aislamiento de servidores MCP en la app real, Windows (TK #145)

- Fecha: 2026-12-27. Windows 11 10.0.26300.
- `npm run test:native:mcp`, dos corridas: sin red y con `-- --with-downloads`. Ejecutable de depuración con `custom-protocol`, compilado desde el árbol de trabajo de la rama `tk/145-aislar-mcp` sobre `develop` `1b722dc`, antes del commit. Datos aislados (`BOETOS_DATA_DIR` temporal); sin proveedor ni claves de la persona.
- La prueba maneja de verdad Ajustes › Servidores MCP por CDP y mira el disco (`icacls`) y el registro de contenedores de Windows.

## Resultado

| Comprobación | Sin red | Con `uvx` real |
|---|---|---|
| El alta desde el panel queda aislada, con internet y sin carpetas | ok | ok |
| Sin carpetas permitidas el servidor no lee ni su script, el aviso lo dice, y su contenedor y su carpeta se crean | ok | ok |
| Al permitir la carpeta descubre herramientas, y el permiso está en la carpeta y en el script | ok | ok |
| Quitar la carpeta retira el permiso de la carpeta y del script | ok | ok |
| Dar de baja el servidor borra su carpeta propia y su contenedor | ok | ok |
| `uvx mcp-server-time` se instala y lista sus tres herramientas aislado | — | ok |
| Dar de baja el `uvx` borra su contenedor | — | ok |

Al terminar no queda ningún contenedor `Boetos.Mcp.*` registrado.

## Qué destapó la app real

Dos cosas que las pruebas de Rust no veían:

- El permiso de una carpeta se aplicaba recién cuando el servidor arrancaba, así que el panel mostraba «puede leer esta carpeta» antes de que fuera cierto. Ahora se aplica al guardar y se retira al quitar.
- El `PATH` del equipo trae el Node de un gestor de versiones por un lanzador, escrito con una barra doble. El código comparaba rutas como texto, no las reconocía iguales y metía el lanzador en el contenedor, donde no llega al Node real. Ahora compara el archivo real.

Además, el motivo por el que un servidor no arranca no llegaba a ningún lado. Ahora se escribe en el registro de la app.

## Sin verificar

- Las tarjetas de aprobación del agente en la app real (el alta por el agente).
- macOS: no hay equipo ni aislamiento.

Las capturas quedan fuera de Git, en la carpeta temporal que imprime la prueba.

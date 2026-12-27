# ADR-0016: Servidores MCP locales aislados en Windows con un AppContainer por servidor

- Estado: Aceptada
- Se decide en: TK #145
- Reemplaza: de [ADR-0007](0007-agente-ajustes-y-mcp.md), que un servidor local corra siempre en modo de confianza. El resto de ese ADR y el de [ADR-0014](0014-claves-atadas-a-su-destino.md) siguen vigentes.

## Contexto

Un servidor MCP local es un programa que Boetos lanza. Corría con todos los permisos de la persona: leía y modificaba sus archivos y usaba la red, sin importar lo que declararan sus herramientas. Aprobar cada llamada controla cuándo se usa, no qué hace el programa. Y la forma habitual de instalar uno es `npx` o `uvx`, que descargan un paquete la primera vez.

Existía un lanzador aislado (`McpStdio::isolated`) que ninguna vía de la app usaba: un AppContainer efímero, sin red ni archivos, donde el servidor solo podía depender de su propio `.exe`.

Antes de decidir se probó con un prototipo descartable, en Windows 11 (compilación 26300), que `server-memory`, `server-everything`, `server-filesystem`, `context7-mcp` y `mcp-server-time` responden dentro de un AppContainer.

## Opciones

1. **Seguir en modo de confianza y advertir.** Descartada: deja el problema que se quiere resolver.
2. **Nivel de integridad bajo.** Descartada: impide escribir, no leer.
3. **Contenedores de Windows o Windows Sandbox.** Descartadas: exigen instalar o activar algo.
4. **Copiar Node y Python dentro de cada contenedor.** Descartada: unos 100 MB por servidor, que quedan sin actualizar.
5. **Un AppContainer por servidor**, con los programas compartidos abiertos solo para lectura.

## Decisión

Opción 5.

- Cada servidor local tiene un modo, **aislado** o **de confianza**, que es parte de su definición.
- **Aislado**, el servidor corre en un contenedor propio (`Boetos.Mcp.<id>`), con la misma identidad en cada sesión, dentro de un Job Object que termina todo su árbol de procesos al cerrar. Solo ve:
  - su carpeta `<datos>\mcp\<id>\`, donde están su hogar, sus temporales y las cachés de npm y de uv;
  - su propio archivo: el ejecutable o el script `.cmd` que la persona eligió, nunca la carpeta donde está;
  - los programas que lo ejecutan (Node, npm, uv, una instalación de Python), solo lectura;
  - las carpetas que la persona permitió, para leer o para leer y escribir;
  - internet, si la persona lo permitió. `localhost` queda siempre cerrado.
- Recibe sus variables y sus claves; nada del resto del entorno de Boetos.
- Si el aislamiento no se puede aplicar, el servidor no corre. Nunca pasa solo a modo de confianza.
- **En Windows, un servidor nuevo queda aislado por defecto**, con internet y sin carpetas, lo agregue la persona o el agente. Los que ya estaban guardados siguen en modo de confianza, a la vista, hasta que la persona los cambie.
- Solo la persona cambia el modo, desde Ajustes. El agente no puede quitar el aislamiento ni cambiar el de un servidor existente.
- No se puede permitir la raíz de un disco, una ruta de red, la carpeta de la persona, las del sistema ni la de datos de Boetos.
- Permitir una carpeta la abre en el disco en el momento, y quitarla, cambiar el modo o dar de baja el servidor la cierra: lo que muestra la app es lo que hay. Si un permiso no se puede cambiar, no cambia nada. Dar de baja el servidor borra también su contenedor y su carpeta.
- En macOS no hay aislamiento: los servidores locales corren en modo de confianza y la app lo dice.

## Consecuencias

- **Límites conocidos.** Un servidor de Node que abre otro programa y lee su salida por un pipe se cuelga dentro del contenedor. El inicio de sesión en el navegador con vuelta a `localhost` no funciona aislado. Para esos queda el modo de confianza, que la persona elige a mano.
- Un servidor que lee sus propios archivos desde otra carpeta (un script, módulos, DLL) necesita esa carpeta permitida como lectura.
- Un servidor con internet puede enviar afuera lo que lea en sus carpetas permitidas.
- Cada servidor descarga sus paquetes en su propia caché: no comparte la de npm ni la de uv con los demás.
- La primera vez que se abre una carpeta grande, Windows recorre todo su contenido para aplicar el permiso (2 a 5 segundos en el prototipo, con la caché cargada). Después no se repite.
- Un servidor aislado puede abrir hasta 32 procesos a la vez.
- El contenedor se registra en el perfil de Windows (`%LOCALAPPDATA%\Packages\Boetos.Mcp.<id>`), fuera de la carpeta de datos: `BOETOS_DATA_DIR` no lo separa. Se borra al dar de baja el servidor.
- Windows cambia la carpeta temporal de un contenedor: Boetos la crea dentro de la del servidor.
- Cambiar de modo rige desde la próxima vez que se abre el servidor; un proceso que ya está corriendo no cambia. Los permisos de carpeta, en el momento.

## Validación

En Windows, un servidor de prueba aislado no lee ni escribe fuera de su carpeta y de las carpetas permitidas, recibe sus variables y su clave y ninguna del entorno, y no llega a `localhost` aunque tenga internet. Al cerrar no queda ningún descendiente. Quitar una carpeta o dar de baja el servidor retira el permiso del disco, y la baja borra la carpeta y el contenedor. Un ejecutable suelto y un `.cmd` abren solo su propio archivo. Las tarjetas dicen el modo, internet y las carpetas en los dos idiomas, y el panel cambia el modo.

Aparte, descargando paquetes (`--ignored`): `npx` con `@modelcontextprotocol/server-everything` y `uvx` con `mcp-server-time` se instalan, listan herramientas y responden una llamada aislados.

En la app real, `npm run test:native:mcp` da de alta un servidor desde el panel, le permite y quita una carpeta y lo da de baja, mirando el disco y el registro de contenedores; con `--with-downloads` instala además un servidor real con `uvx` ([registro](../registros/2026-12-27-aislamiento-mcp-windows.md)).

Falta: macOS, y las tarjetas de aprobación del agente en la app real.

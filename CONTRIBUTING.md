# Cómo contribuir

Gracias por ayudar. Este documento define cómo reportar problemas, qué evidencia hace falta y cómo se integran los cambios. Las reglas internas de desarrollo (TK, comandos, documentación) están en [AGENTS.md](AGENTS.md).

## Quién puede hacer qué

| Quién | Ramas `main` y `develop` | Otras ramas | Pull requests |
|---|---|---|---|
| Mantenedor (`@estebanyofre`) | Push directo | Sí | Los decide |
| Cualquier otra persona | **Sin push** | Solo en su rama o fork (`tk/<número>-<resumen>`) | Sí, hacia `develop` |

- Los PR se abren contra `develop`. El mantenedor decide a qué rama se integra cada uno (`develop`, `main` u otra) y puede cambiarle la rama destino.
- Nadie, salvo el mantenedor, mergea en `main` ni en `develop`.
- Cada PR necesita la aprobación del mantenedor (lo exige `CODEOWNERS`) y debe pasar las validaciones locales de [AGENTS.md](AGENTS.md) (sección «Comandos»).

### Cómo lo aplica GitHub

Estas reglas viven en la configuración del repositorio (Settings → Rules → Rulesets), no en archivos:

| Ruleset | Qué exige | Quién puede saltearlo |
|---|---|---|
| `main y develop: solo integra el mantenedor` | PR con la aprobación de `CODEOWNERS`; una aprobación vence si llegan commits nuevos | Solo el mantenedor (rol admin) |
| `main y develop: historia intacta` | Sin borrado de la rama ni force-push | Nadie |
| `tags v*: solo el mantenedor` | Sin crear, mover ni borrar tags `v*`, que disparan la publicación | Solo el mantenedor (rol admin) |

- Los workflows de un PR de una persona externa no corren hasta que el mantenedor los aprueba.
- Las acciones de GitHub van fijadas por SHA completo: con un tag o una rama, el workflow falla.
- GitHub rechaza un push que contenga un secreto que reconozca. Si pasa, sacalo del commit y rotá la clave.
- Un release publicado es inmutable: no se le pueden agregar, cambiar ni quitar archivos, ni mover su tag. El APK y su `.sha256` se suben mientras está en borrador; un error después de publicar se corrige con una versión nueva.
- CodeQL analiza el código (JavaScript/TypeScript, Rust, Python y workflows) con la configuración predeterminada de GitHub; no cubre el código Android en Java/Kotlin. Los resultados están en Security → Code scanning.
- No hay checks obligatorios mientras `ci.yml` siga desactivado: bloquearían todos los PR. Al rehabilitarlo, sumalos al primer ruleset.

## Reportar un problema

1. **Buscá antes**: revisá issues abiertos y cerrados. Si ya existe, sumá tu entorno y evidencia como comentario en vez de abrir otro.
2. Usá la plantilla **Reporte de error**. Los issues en blanco están deshabilitados.
3. Un issue = un problema. Si ves dos cosas, abrí dos issues.
4. Escribí en español o en inglés.
5. Si es una vulnerabilidad de seguridad, **no abras un issue público**: seguí la [política de seguridad](SECURITY.md), que usa un aviso privado de GitHub.
6. Las ideas y mejoras se discuten en un issue antes de escribir código. Una tarea de desarrollo (TK) la crea el mantenedor; no empieces a implementar sin su visto bueno.

### Cómo describirlo

- **Título**: concreto, con lo que falla y dónde («El panel no recibe foco al abrir con el atajo en monitor secundario»). Evitá «no anda» o «bug».
- **Pasos para reproducir**: numerados, mínimos, desde la app recién abierta.
- **Esperado vs. obtenido**: separados, con el texto exacto de los errores.
- **Frecuencia**: siempre, a veces (y cuándo) o una vez. Si empezó tras un cambio, cuál.
- **Hechos, no hipótesis**: si sospechás la causa, ponelo aparte.

### Evidencia que hay que adjuntar

- **Captura o grabación corta** (menos de 30 s) de la ventana afectada, no del escritorio completo. Para fallos de foco, gestos o animación, la grabación vale más que la captura.
- **Log** de `<datos>\logs\boetos.log` (carpeta de datos de la app; respeta `BOETOS_DATA_DIR`). Para más detalle, arrancá con `BOETOS_LOG=debug`, reproducí y recortá las líneas alrededor del error. El registro no debe contener secretos, pero revisalo igual.
- **Cierres inesperados**: hora aproximada y última acción realizada.
- Si probaste con datos aislados (`BOETOS_DATA_DIR` a una carpeta temporal), decilo: descarta que sea un problema de tus datos.
- Si no podés aportar algo, explicá por qué. Un issue sin pasos ni entorno se cierra pidiendo esos datos.

### Qué datos del equipo informar

Sirven para saber si pasa en otros equipos o solo en el tuyo.

- **Boetos**: versión o commit SHA, origen (instalador MSI o compilación propia), proveedor de IA y modelo, si la voz local está activada.
- **Sistema operativo**: nombre, versión y build exacta, arquitectura (x64/ARM64), idioma y región.
- **Hardware**: CPU, RAM, GPU y versión de driver.
- **Pantallas**: cantidad, resolución, escala (%), frecuencia y cuál es la principal. Muchos fallos de ventana, foco y tamaño dependen de esto.
- **Software relacionado**: versión de WebView2 (Windows), antivirus, VPN y utilidades que interceptan atajos o ventanas.

### Privacidad

Nunca publiques claves, tokens, rutas con nombres de personas ni contenido de personas (mensajes, archivos, repositorios privados). Reemplazalos por `<redactado>` en texto, logs y capturas. Si el mantenedor detecta un secreto en un issue, lo edita y pide rotar la clave.

## Proponer cambios (pull requests)

1. Esperá a que el issue esté aprobado por el mantenedor.
2. Creá una rama `tk/<número>-<resumen>` desde `develop` (en tu fork si no tenés acceso de escritura).
3. Cada commit referencia el issue: `(#N)`.
4. Corré las validaciones locales de [AGENTS.md](AGENTS.md) (sección «Comandos»). El CI de GitHub está desactivado hasta tener una corrida en verde.
5. Abrí el PR hacia `develop` con la plantilla completa: qué cambia, issue, cómo se probó y entorno de las pruebas manuales.
6. Cambios de UI, foco o gestos: adjuntá evidencia según [Pruebas gráficas locales](Docs/LOCAL_GRAPHICAL_TESTING.md#política-de-evidencia).
7. Actualizá en el mismo PR los documentos que el cambio invalide.
8. Lo que aportás se publica con la licencia [MIT](LICENSE) del proyecto; no incluyas código de otros sin su licencia y su aviso en [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
9. Un PR = un cambio. No mezcles refactors ajenos al issue.
10. El mantenedor revisa y decide dónde integrarlo; puede pedir cambios o redirigirlo.

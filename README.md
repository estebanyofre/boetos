# Boetos

[![versión](https://img.shields.io/github/v/release/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=versi%C3%B3n)](https://github.com/estebanyofre/boetos/releases/latest)
[![descargas](https://img.shields.io/github/downloads/estebanyofre/boetos/total?color=63d68a&labelColor=12161c&label=descargas)](https://github.com/estebanyofre/boetos/releases)
[![Android](https://img.shields.io/badge/Android-app%20compañera-63d68a?labelColor=12161c&logo=android&logoColor=white)](#app-para-android)
[![personajes](https://img.shields.io/badge/personajes-5-63d68a?labelColor=12161c)](Docs/ANIMATION_CATALOG.md#temas-de-personaje)
[![licencia](https://img.shields.io/badge/licencia-MIT-63d68a?labelColor=12161c)](LICENSE)
[![estrellas](https://img.shields.io/github/stars/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=estrellas)](https://github.com/estebanyofre/boetos/stargazers)

[![CI](https://img.shields.io/github/actions/workflow/status/estebanyofre/boetos/ci.yml?branch=main&labelColor=12161c&label=CI)](https://github.com/estebanyofre/boetos/actions/workflows/ci.yml)
[![instaladores](https://img.shields.io/github/actions/workflow/status/estebanyofre/boetos/release.yml?labelColor=12161c&label=instaladores)](https://github.com/estebanyofre/boetos/actions/workflows/release.yml)
[![cobertura](https://img.shields.io/codecov/c/github/estebanyofre/boetos/main?labelColor=12161c&label=cobertura)](https://codecov.io/gh/estebanyofre/boetos)

[![issues abiertos](https://img.shields.io/github/issues/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=issues%20abiertos)](https://github.com/estebanyofre/boetos/issues)
[![issues cerrados](https://img.shields.io/github/issues-closed/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=issues%20cerrados)](https://github.com/estebanyofre/boetos/issues?q=is%3Aissue+is%3Aclosed)
[![PR abiertos](https://img.shields.io/github/issues-pr/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=PR%20abiertos)](https://github.com/estebanyofre/boetos/pulls)
[![colaboradores](https://img.shields.io/github/contributors/estebanyofre/boetos?color=63d68a&labelColor=12161c&label=colaboradores)](https://github.com/estebanyofre/boetos/graphs/contributors)
[![último commit](https://img.shields.io/github/last-commit/estebanyofre/boetos/develop?color=63d68a&labelColor=12161c&label=%C3%BAltimo%20commit)](https://github.com/estebanyofre/boetos/commits/develop)

> **«Dejá, yo me encargo».**

Boetos es un asistente de escritorio con un avatar 2D siempre a mano y un panel de conversación. Le pedís cosas en lenguaje natural, delega el trabajo en agentes que podés supervisar y te muestra en todo momento qué está haciendo. Ahora además tiene una [app para Android](#app-para-android) para hablar desde el teléfono con el agente de tu computadora. El escritorio está hecho para Windows y macOS, pero solo se probó en Windows ([Estado](Docs/IMPLEMENTATION_STATUS.md)).

> Estado: implementación en curso (v1.1.1).

## Índice

- [Para qué sirve y qué podés hacer](#para-qué-sirve-y-qué-podés-hacer)
- [App para Android](#app-para-android)
- [Instalación](#instalación)
- [Cómo se compila](#cómo-se-compila)
- [Desarrollo local](#desarrollo-local)
- [Manuales y documentación](#manuales-y-documentación)
- [Tecnología](#tecnología)
- [Cómo está construido y arquitectura](#cómo-está-construido-y-arquitectura)
- [Estructura del repositorio](#estructura-del-repositorio)
- [Privacidad y seguridad](#privacidad-y-seguridad)
- [Contribuir](#contribuir)
- [Licencia](#licencia)

## Para qué sirve y qué podés hacer

Boetos vive en el escritorio como un avatar que no roba el foco y un panel que se abre con un atajo (`Ctrl+Mayús+Espacio`, `⌘+Mayús+Espacio` en macOS). Con él podés:

- **Conversar** con un modelo de lenguaje (OpenAI y compatibles, Anthropic, Gemini u Ollama local), con respuestas en streaming. La clave se guarda en el almacén de credenciales del sistema.
- **Revisar cambios de código (diffs):** resume y señala riesgos con referencias verificadas a archivo y líneas; nunca confirma una referencia inventada. Si el diff es grande, lo divide en subtareas.
- **Delegar en agentes:** un agente principal («Boetos») y subagentes con prompt, modelo y tope de vueltas propios; vista de actividad en tiempo real, cancelación y reintento.
- **Automatizar:** cron y hooks (corren con la app abierta).
- **Armar workflows:** grafos de pasos que corren solos, pedidos en el chat o dibujados en un editor visual ([Workflows](Docs/WORKFLOWS.md)).
- **Decidir cuánto control querés:** cada chat es Manual, Semiautomático o Automático ([Aprobaciones](Docs/SECURITY_MODEL.md#aprobaciones)).
- **Trabajar en proyectos:** registrar carpetas, preguntarle por su estado de git y sus archivos recientes, y abrir chats de proyecto donde el agente lee su `AGENTS.md`, edita archivos y ejecuta comandos en esa carpeta.
- **Usarlo desde el teléfono:** chatear y aprobar lo que pide el agente desde Android ([abajo](#app-para-android)).
- **Extender:** skills (instrucciones), servidores MCP (locales, aislados en Windows, y remotos) con permisos revocables y perfiles de modelo.
- **Voz:** dictado y respuestas habladas y escucha activa, con motores locales o de nube.
- **Personalizar:** temas de personaje (`theme.json` + `character.svg`), idioma español/inglés, inicio con el sistema, tamaño y sonidos.

El avatar refleja lo que pasa (pensando, trabajando, terminó, error) sin que tengas que abrir el panel. Cerrar las ventanas no cancela el trabajo.

## App para Android

La app es un control remoto del Boetos de tu computadora: **el agente, las claves y los archivos siguen en la PC**, que tiene que estar encendida y con Boetos abierto. No hay servidor propio ni hace falta IP pública: los dos aparatos se conectan cifrados con [iroh](https://www.iroh.computer), directo o por un relay.

```mermaid
flowchart LR
  Phone["App Android"] <-->|"conexión cifrada, vinculada por QR"| PC["Boetos en tu computadora"]
  PC --> Agent["Agente"]
  Agent --> Model["Modelo"]
  Agent --> Things["Tus proyectos, memoria y herramientas"]
```

- Chats agrupados por proyecto, con respuestas en vivo.
- El mismo tema que elijas en la PC: colores y personaje.
- Recordatorios que suenan en la PC y en el teléfono, también con la app cerrada.
- Nivel de aprobación y proyecto de cada chat, como en el escritorio.
- Aprobar o rechazar lo que pide el agente.
- Dictado, lectura de respuestas y conversación manos libres.
- Vinculación por QR con código de 6 dígitos, y huella o PIN para abrir la app.

Claves, ajustes y servidores MCP solo se tocan en la PC. Ojo: un chat de proyecto en «Automático» escribe archivos y ejecuta comandos sin preguntar, también desde el teléfono.

> Desde la 1.0.4, el APK está en la [página de versiones](https://github.com/estebanyofre/boetos/releases), junto a los instaladores: usá la misma versión en la PC y en el teléfono (Android 11 o más nuevo, arm64). Es una compilación de desarrollo, firmada con una llave de depuración, y no está en Google Play. Para compilarla: [mobile/README.md](mobile/README.md).

Cómo está armada y cómo trabaja con el agente: [La app del teléfono](Docs/MOBILE.md).

## Instalación

### Con el instalador (Windows)

1. Generá o descargá el `.msi` (`Boetos_<versión>_x64_es-ES.msi`) y verificá su hash SHA-256 con el archivo `.sha256` que lo acompaña.
2. Ejecutalo y seguí el asistente. También hay un instalador NSIS (`Boetos_<versión>_x64-setup.exe`).
3. Abrí Boetos desde el menú Inicio; el avatar aparece en el escritorio y hay un icono en la bandeja.
4. Abrí el panel (atajo o clic en el avatar) → **Ajustes** → elegí proveedor, pegá la clave y elegí un modelo.

El instalador todavía **no está firmado** ni probado en un equipo limpio. Guía paso a paso: [Manual de usuario, sección 1](Docs/manual/MANUAL_USUARIO_ES.md).

### Desde el código fuente

Seguí [Cómo se compila](#cómo-se-compila) y ejecutá el binario resultante.

## Cómo se compila

### Requisitos

- **Node 24.21.0** (`.node-version`) y **Rust 1.100.0** con clippy y rustfmt (`rust-toolchain.toml`). No subir de canal.
- Windows: WebView2 y Visual Studio Build Tools (MSVC). macOS: Xcode Command Line Tools.
- Para el MSI: red la primera vez (descarga WiX) y PowerShell.

### Pasos (el frontend va primero)

```bash
npm ci                 # nunca instalar sin lock
npm run build          # svelte-check + vite build -> dist/ (tauri-build lo exige)

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --workspace --locked --features boetos/custom-protocol   # incluye el frontend empaquetado
```

Instalador MSI (solo Windows): `pwsh -File scripts\build-installer.ps1` (`-SkipFrontend` reutiliza `dist/`). Deja el `.msi` y su SHA-256 en `installer/`.

Al subir un tag `vX.Y.Z` que coincida con la versión del código, [release.yml](.github/workflows/release.yml) genera en GitHub el MSI y el NSIS de Windows y los deja en un release en borrador.

### Pruebas

| Qué | Comando |
|---|---|
| Unitarios del frontend, contrato de permisos y documentos | `npm run test:unit` |
| Cobertura de los unitarios del frontend | `npm run coverage:unit` |
| Solo enlaces, DER y manuales | `npm run check:docs` |
| Un solo paquete | `cargo test -p boetos-tasks --test migrations --locked` |
| E2E de frontend (Edge headless, IPC simulado; requiere `npm run build` y Python `playwright`) | `npm run test:e2e` |
| E2E nativa (solo Windows, app real con proveedor stub local; cerrá otras instancias) | `npm run test:native` |
| Chat y fluidez en la app real (solo Windows, proveedor stub local) | `npm run test:native:chat` |
| Evaluaciones grabadas (sin red ni claves) | `cargo run --locked -p boetos-review --bin review-evals` y `cargo run --locked -p boetos-provider --bin real-evals -- --replay` |
| Bundle por ventana | `node .github/workflows/scripts/check-bundle-size.mjs --dist dist --entries avatar,panel,workflows` |

La evaluación con proveedor real (`real-evals -- --i-accept-billing ...`) es facturable y solo se corre a mano ([Calidad y evaluaciones](Docs/QUALITY_AND_EVALS.md)). El CI de GitHub Actions repite las validaciones locales en `main`, `develop` y los PR que las apuntan.

### Contrato IPC generado

El contrato TypeScript se genera desde Rust (no editar a mano):

```bash
cargo run --locked -p boetos --bin export_ipc -- src/shared/ipc.generated.ts
cargo run --locked -p boetos-tasks --bin export-types -- src/shared/task-ipc
cargo run --locked -p boetos-workflows --bin export-types -- src/shared/workflow-ipc
# verificar drift: agregar --check antes de la ruta
```

## Desarrollo local

- `npm run dev` (Vite en el puerto 1420) y, en otra terminal, `cargo run` desde `src-tauri/`.
- El shell es de instancia única: cerrá instancias previas antes de cada prueba.
- Variables útiles: `BOETOS_PANEL_SHORTCUT`, `BOETOS_MOVE_SHORTCUT`, `BOETOS_TALK_SHORTCUT`, `BOETOS_LAZY_PANEL=1`, `BOETOS_TRAY_ONLY=1`, `BOETOS_LOG=error|warn|info|debug` y `BOETOS_DATA_DIR=<ruta>` (datos aislados). Detalle en [src-tauri/README.md](src-tauri/README.md).
- Registro en `<datos>\logs\boetos.log` (rotación 5 × 2 MiB); nunca guarda secretos ni contenido personal.
- Flujo de trabajo: todo cambio parte de un TK (issue de GitHub) y una rama `tk/<número>-<resumen>`. Ver [AGENTS.md](AGENTS.md).

## Manuales y documentación

**Manuales de usuario**

- [Manual de usuario (español)](Docs/manual/MANUAL_USUARIO_ES.md)
- [User manual (English)](Docs/manual/USER_MANUAL_EN.md)

**App Android**

- [Arquitectura y cómo trabaja con el agente](Docs/MOBILE.md)
- [Compilar e instalar](mobile/README.md)

**Especificación**

| Documento | Contenido |
|---|---|
| [Índice de documentación](Docs/README.md) | Mapa de toda la especificación |
| [Requisitos](Docs/REQUIREMENTS.md) | Alcance, prioridades y criterios de aceptación |
| [Arquitectura](Docs/ARCHITECTURE.md) | Módulos, flujo de tareas, etapas, IPC y ventanas |
| [Calidad y evaluaciones](Docs/QUALITY_AND_EVALS.md) | Validación, golden set y métricas |
| [Protocolo de agentes](Docs/AGENT_PROTOCOL.md) | Coordinador, subagentes, MCP y skills |
| [Workflows](Docs/WORKFLOWS.md) | Disparadores, ejecución, editor y propuestas del agente |
| [Seguridad](Docs/SECURITY_MODEL.md) | Permisos, privacidad y aislamiento |
| [Voz y avatar](Docs/VOICE_AND_AVATAR.md) | Dirección visual, accesibilidad y audio |
| [Movimiento](Docs/MOTION.md) / [Catálogo de animaciones](Docs/ANIMATION_CATALOG.md) | Animación del avatar y formato de temas |
| [Rendimiento](Docs/PERFORMANCE.md) | Hipótesis y protocolo de medición |
| [DER](Docs/DER.md) / [UML](Docs/UML.md) | Datos y diagramas |
| [Plan de desarrollo](Docs/DEVELOPMENT_PLAN.md) | Fases y criterios de salida |
| [Estado de la implementación](Docs/IMPLEMENTATION_STATUS.md) | Qué existe y qué falta |
| [Pruebas gráficas locales](Docs/LOCAL_GRAPHICAL_TESTING.md) | Procedimiento manual y evidencia |
| [Decisiones (ADR)](Docs/adr/README.md) | Decisiones de arquitectura |
| [Glosario](GLOSSARY.md) | Lenguaje común del dominio |

## Tecnología

| Capa | Tecnología |
|---|---|
| Shell de escritorio | [Tauri 2](https://tauri.app) (WebView2 en Windows, WKWebView en macOS), bandeja, atajos globales, instancia única, notificaciones, autoarranque |
| Backend / dominio | Rust (edición 2024, 1.100.0), Tokio, Serde, ts-rs (contrato TypeScript) |
| Frontend | Svelte 5, TypeScript, Vite 8; avatar en SVG por capas |
| Persistencia | SQLite con migraciones versionadas (escritor único, [ADR-0003](Docs/adr/0003-acceso-a-sqlite.md)) |
| Credenciales | Credential Manager (Windows) y Keychain (macOS) vía `keyring` |
| Modelos | OpenAI y compatibles, Anthropic, Gemini y Ollama local |
| Voz | whisper.cpp ([ADR-0005](Docs/adr/0005-whisper-local.md)) o faster-whisper locales, reconocimiento de Windows, Web Speech, OpenAI y Gemini |
| Extensiones | Model Context Protocol (MCP) por stdio y HTTP, skills y temas de personaje |
| Pruebas | `cargo test`, Playwright sobre Edge headless, E2E nativa con proveedor stub |
| Teléfono | App Android con Tauri 2 y Svelte; túnel [iroh](https://www.iroh.computer) ([ADR-0018](Docs/adr/0018-acceso-desde-el-celular.md)) |
| Empaquetado | MSI (WiX) y NSIS en Windows; app y dmg en macOS; APK de desarrollo en Android |

## Cómo está construido y arquitectura

Boetos es un **monolito modular Rust con arquitectura hexagonal ligera**: el dominio no depende de Tauri, Tokio ni SQLite, y los adaptadores se inyectan al arrancar.

```mermaid
flowchart LR
  Avatar["Svelte: ventana avatar"] --> Shell["Tauri: IPC, bandeja, atajo y ventanas"]
  Panel["Svelte: ventana panel"] --> Shell
  Tray["Bandeja del SO"] --> Shell
  Phone["App Android"] -->|"boetos-remote"| Shell
  Shell --> App["Servicio de tareas (casos de uso Rust)"]
  App --> Domain["Dominio: tareas, intentos y etapas"]
  App --> Quality["Preparación de entrada y validación de salida"]
  App --> Ports["Puertos: repositorios, ejecución e infraestructura"]
  Adapters["Adaptadores: proveedor, SQLite, credenciales"] --> Ports
  App --> Events["Eventos de actividad"]
  Events --> Shell
  Shell --> Avatar
  Shell --> Panel
```

Crates del workspace:

| Crate | Responsabilidad |
|---|---|
| `src-tauri` (`boetos`) | Shell: composición, IPC por área, ventanas, bandeja, gesto del avatar y adaptadores por SO |
| `boetos-tasks` | Tareas, conversaciones, perfiles, catálogo MCP y skills, orquestación, proyectos; adaptador SQLite |
| `boetos-review` | Calidad: preparación del diff, validación, evals (código puro y determinista) |
| `boetos-provider` | Proveedores de modelos, prompts, streaming y respuestas grabadas |
| `boetos-voice` | Reconocimiento y síntesis de voz |
| `boetos-workflows` | Workflows: modelo, validación, catálogo de componentes, motor y planificador |
| `boetos-remote` | Acceso desde el teléfono: protocolo, vinculación y túnel, para la PC y para la app |

Ideas clave:

- **Tareas con estados y etapas:** cada tarea tiene intentos; los cambios de estado y etapa se persisten junto con un evento (transacción única) y se publican después. SQLite es la fuente de verdad; el flujo parcial de texto es efímero.
- **Calidad verificable:** en la revisión, Rust numera archivos y hunks, el modelo responde con salida estructurada y un validador comprueba esquema y referencias, con un único reintento de reparación.
- **Puertos y adaptadores:** repositorios, ejecutor, proveedor y credenciales son intercambiables; hay perfiles de producción (SQLite + credenciales del SO), demo (ejecutor simulado) y pruebas (memoria + respuestas grabadas).
- **Ventanas:** las crea el shell; el avatar no es activable y es click-through. El gesto pertenece al host y la UI solo proyecta la actividad persistida.
- **Sin red en el WebView:** la CSP solo permite IPC y la interfaz no tiene una terminal; los comandos solo los ejecuta el agente, en un chat de proyecto y según su nivel.

Detalle completo en [Arquitectura](Docs/ARCHITECTURE.md), [DER](Docs/DER.md) y [UML](Docs/UML.md).

## Estructura del repositorio

```text
Cargo.toml, package.json, vite.config.ts   # Workspace Cargo y proyecto npm en la raíz
src/                                       # Frontend Svelte: avatar/, panel/, workflows/, shared/ (avatar, temas, i18n es/en, IPC generado)
src-tauri/                                 # Shell Tauri: IPC, ventanas, bandeja, native/ (windows, macos), themes/, capabilities/
crates/                                    # boetos-tasks, boetos-review, boetos-provider, boetos-voice, boetos-workflows, boetos-remote
mobile/                                    # App Android: proyecto Tauri aparte
tests/                                     # unit/ (frontend, permisos, documentos) y e2e/ (navegador y app real)
scripts/                                   # Instalador, medición y pruebas locales
Docs/                                      # Especificación, manuales, ADR y registros
.agents/skills/                            # Skills para agentes de código (no son código del producto)
```

## Privacidad y seguridad

- Las credenciales viven en el almacén del sistema, por referencia, y nunca vuelven a la interfaz ni a SQLite.
- Lo que envía a un proveedor remoto lo decidís vos; hay opción local con Ollama y voz local.
- **Los servidores MCP locales corren aislados en Windows:** solo ven su carpeta, su archivo, los programas que los ejecutan y las carpetas que permitas, y nunca llegan a `localhost`. Podés pasar uno a modo de confianza a mano, y en macOS corren con tus permisos ([Seguridad](Docs/SECURITY_MODEL.md#qué-puede-tocar-un-agente)).
- **Los chats de proyecto ejecutan comandos con tus permisos:** los archivos no salen de la carpeta, un comando sí puede.
- El acceso desde el teléfono viene apagado y solo entran los aparatos que vincules ([Seguridad](Docs/SECURITY_MODEL.md#acceso-desde-el-celular)).
- El registro nunca contiene secretos ni contenido de personas.

## Contribuir

Para reportar errores, aportar evidencia y abrir PR, leé [CONTRIBUTING.md](CONTRIBUTING.md). Para el desarrollo, leé [AGENTS.md](AGENTS.md) (flujo de TK y ramas, comandos, convenciones de documentación) y el [Plan de desarrollo](Docs/DEVELOPMENT_PLAN.md). Cada cambio que invalide un documento lo actualiza en el mismo commit.

## Licencia

[MIT](LICENSE): podés usar, modificar y redistribuir el código, también con fines comerciales, si conservás el aviso de copyright y el texto de la licencia. Lo que es de otros autores está en [Avisos de terceros](THIRD_PARTY_NOTICES.md).

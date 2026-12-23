# Boetos — documentación de desarrollo

**Eslogan:** «Dejá, yo me encargo».

La [investigación y visión original](proyecto_brujula_investigacion_y_base_de_diseno.md) (no incluida en el repo) describe el producto completo. Esta especificación propone cómo construirlo y reordena la entrega para validar primero la experiencia de escritorio, la calidad de respuesta y una tarea supervisable. Donde difieran, prevalecen los documentos de esta tabla.

| Documento | Contenido |
|---|---|
| [Requisitos](REQUIREMENTS.md) | Alcance, prioridades y criterios de aceptación |
| [Arquitectura](ARCHITECTURE.md) | Módulos Rust, flujo de tareas, etapas, errores, IPC y ventanas |
| [Calidad y evaluaciones](QUALITY_AND_EVALS.md) | Preparación de entrada, salida estructurada, validación, golden set y métricas |
| [Movimiento](MOTION.md) | Tokens de movimiento, gramática del avatar, histéresis y animaciones del panel |
| [Catálogo de animaciones](ANIMATION_CATALOG.md) | Animaciones del avatar, disparadores, props, respaldos, prioridades y formato de los temas de personaje |
| [Rendimiento](PERFORMANCE.md) | Hipótesis, técnicas obligatorias, protocolo de medición y controles de CI |
| [Glosario](../GLOSSARY.md) | Lenguaje común del dominio |
| [DER](DER.md) | Entidades, relaciones y persistencia SQLite |
| [UML](UML.md) | Clases, estados, etapas y secuencias en Mermaid |
| [Coordinador, subagentes y catálogo](AGENT_PROTOCOL.md) | Perfiles, prompts, asignaciones MCP, skills y calidad delegada |
| [Seguridad](SECURITY_MODEL.md) | Permisos, privacidad y aislamiento |
| [Experiencia visual y voz](VOICE_AND_AVATAR.md) | Dirección visual, señales del avatar, accesibilidad y audio |
| [Plan de desarrollo](DEVELOPMENT_PLAN.md) | Entregas, dependencias, TDD y preparación de releases |
| [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md) | Procedimiento manual con sesión gráfica, checklist por plataforma y política de evidencia |
| [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md) | Protocolo PERF-01, plantillas de registro y activación de los controles PERF-02 en CI |
| [Manual de usuario (español)](manual/MANUAL_USUARIO_ES.md) / [User manual (English)](manual/USER_MANUAL_EN.md) | Cómo usar todas las funciones de la app, para quien la usa |
| [Estado de la implementación](IMPLEMENTATION_STATUS.md) | Qué existe, qué se verificó y qué falta por fase, con las decisiones pendientes |
| [Interfaces de los agentes por CLI](AGENT_CLI_INTERFACES.md) | Qué permiten las interfaces programáticas de Claude Code, Codex y OpenCode en Windows, comparación con ACP, condiciones de cuenta y recomendación para el ADR (investigación histórica, TK #65; la función se retiró en el TK #93) |
| [Decisiones (ADR)](adr/README.md) | Shell de escritorio, motor de animación, acceso a SQLite, voz, temas de personaje, agente con ajustes y MCP, y workflows |

Estado: implementación inicial en curso. Los diagramas y el DER describen el diseño objetivo. Los valores de rendimiento, tiempos y umbrales de calidad son hipótesis iniciales que deben medirse y acordarse.

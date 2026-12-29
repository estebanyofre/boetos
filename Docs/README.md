# Boetos — documentación de desarrollo

**Eslogan:** «Dejá, yo me encargo».

La investigación y visión original (`proyecto_brujula_investigacion_y_base_de_diseno.md`, no incluida en el repo) describe el producto completo. Esta especificación propone cómo construirlo y reordena la entrega para validar primero la experiencia de escritorio, la calidad de respuesta y una tarea supervisable. Donde difieran, prevalecen los documentos de esta tabla.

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
| [Coordinador, subagentes y catálogo](AGENT_PROTOCOL.md) | Agentes, acciones, topes, servidores MCP y skills; al final, el diseño pendiente |
| [Workflows](WORKFLOWS.md) | Disparadores, ejecución, editor y propuestas del agente |
| [Seguridad](SECURITY_MODEL.md) | Qué puede tocar un agente, tabla única de aprobaciones y privacidad |
| [Política de seguridad](../SECURITY.md) | Versiones con soporte y cómo reportar una vulnerabilidad en privado |
| [Experiencia visual y voz](VOICE_AND_AVATAR.md) | Dirección visual, señales del avatar, accesibilidad y audio |
| [Plan de desarrollo](DEVELOPMENT_PLAN.md) | Entregas, dependencias, TDD y preparación de releases |
| [La app del teléfono](MOBILE.md) | Arquitectura de la app Android, vinculación, cómo trabaja con el agente y sus límites |
| [Compilar la app Android](../mobile/README.md) | Requisitos, comandos y archivos del proyecto `mobile/` |
| [Pruebas gráficas locales](LOCAL_GRAPHICAL_TESTING.md) | Procedimiento manual con sesión gráfica, checklist por plataforma y política de evidencia |
| [Medición local fase 0](LOCAL_MEASUREMENT_PHASE_0.md) | Protocolo PERF-01, plantillas de registro y activación de los controles PERF-02 en CI |
| [Registros](registros/2026-12-18-fase-0-referencias.md) | Mediciones, sesiones de prueba e [investigación de agentes por CLI](registros/2026-12-21-interfaces-cli.md). Son de su fecha: no se actualizan |
| [Manual de usuario (español)](manual/MANUAL_USUARIO_ES.md) / [User manual (English)](manual/USER_MANUAL_EN.md) | Cómo usar todas las funciones de la app, para quien la usa |
| [Estado de la implementación](IMPLEMENTATION_STATUS.md) | Qué existe, qué se verificó y qué falta por área y por fase, con las decisiones pendientes |
| [Decisiones (ADR)](adr/README.md) | Shell de escritorio, motor de animación, acceso a SQLite, voz, temas de personaje, agente con ajustes y MCP, workflows, chats de proyecto y acceso desde el teléfono |

`npm run check:docs` comprueba enlaces, anclas, que el DER tenga todas las tablas y columnas y que los dos manuales tengan las mismas secciones. El DER y los estados de UML describen lo implementado. Los valores de rendimiento, tiempos y umbrales de calidad son hipótesis iniciales que deben medirse y acordarse.

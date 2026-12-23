# ADR-0015: Lo que cambia la app sin la persona delante siempre deja una tarjeta

- Estado: Aceptada
- Se decide en: TK #120
- Reemplaza: de [ADR-0013](0013-niveles-de-aprobacion.md), que Automático no pregunte nada, solo para subagentes y automatizaciones. El resto de ese ADR sigue vigente.

## Contexto

Un subagente o una automatización que necesitaba cambiar un ajuste, agregar un servidor MCP, proponer un workflow o usar una skill de un servidor recibía un rechazo. La persona no se enteraba y la tarea quedaba a medias sin explicación.

Habilitarlo sin más tenía un problema: en Automático se aplicaría solo, y una automatización suele leer textos ajenos (una página, un correo) sin nadie mirando.

## Opciones

1. **Seguir rechazando.** Descartada: es el problema que se quiere resolver.
2. **Aplicar el nivel tal cual.** Descartada: un texto malicioso podría instalar un servidor MCP de madrugada.
3. **Permitirlo, pero siempre con tarjeta**, aunque el nivel sea Automático.

## Decisión

Opción 3.

- Sin la persona delante, cambiar un ajuste, agregar o quitar un servidor MCP, iniciar sesión en uno, cambiar una herramienta, usar una skill de un servidor y proponer un workflow **en Automático se tratan como en Semiautomático**: tarjeta en un chat, aviso y la ejecución sigue. Un «siempre» ya dado vale.
- En un chat, Automático no cambia.
- Un paso de un workflow no tiene dónde dejar una tarjeta: a él se le siguen rechazando.
- Abrir Ajustes, ensayar, correr y pausar un workflow siguen siendo solo de un chat.

## Consecuencias

- Una automatización en Automático puede quedar esperando una decisión. Es a propósito.
- Las herramientas MCP ya habilitadas y las demás acciones siguen el nivel sin cambios.
- A subagentes y automatizaciones se les ofrecen más acciones: entra en la evaluación con proveedor real que está pendiente.

## Validación

Cada caso, en Manual y en Automático, sobre el orquestador con un anfitrión falso; y qué acciones se ofrecen en un chat, en una ejecución y en un paso de un workflow. Falta probar a mano con un proveedor real.

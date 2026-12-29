# UML — tareas, ejecuciones y workflows

El `ServicioDeTareas` es el conjunto de casos de uso Rust. No es el Coordinador, que es el agente principal descrito en [Coordinador, subagentes y catálogo](AGENT_PROTOCOL.md).

## Clases de dominio y aplicación

```mermaid
classDiagram
  class Tarea {
    +id
    +objetivo
    +estadoActual()
  }
  class Intento {
    +id
    +numero
    +estado
    +etapa
    +versionPrompt
    +transicionar(destino)
    +cambiarEtapa(etapa)
  }
  class Resultado {
    +resumen
    +referencias
    +informeValidacion
    +omisiones
  }
  class ServicioDeTareas {
    +iniciar(solicitud)
    +cancelar(tareaId)
    +obtenerActividad()
  }
  class PreparadorDeEntrada {
    +preparar(diff, presupuesto) EntradaNumerada
  }
  class ValidadorDeSalida {
    +validar(salida, manifiesto) InformeValidacion
  }
  class Ejecutor {
    <<interface>>
    +ejecutar(entrada, cancelacion)
  }
  class RepositorioDeTareas {
    <<interface>>
    +crear(solicitud)
    +transicionar(cambio)
  }
  class LectorDeActividad {
    <<interface>>
    +snapshot()
  }
  class PersistenciaSQLite
  class PersistenciaEnMemoria
  Tarea "1" *-- "1..*" Intento
  Intento "1" *-- "0..1" Resultado
  ServicioDeTareas ..> Tarea
  ServicioDeTareas ..> PreparadorDeEntrada
  ServicioDeTareas ..> ValidadorDeSalida
  ServicioDeTareas ..> Ejecutor
  ServicioDeTareas ..> RepositorioDeTareas
  ServicioDeTareas ..> LectorDeActividad
  RepositorioDeTareas <|.. PersistenciaSQLite
  LectorDeActividad <|.. PersistenciaSQLite
  RepositorioDeTareas <|.. PersistenciaEnMemoria
  LectorDeActividad <|.. PersistenciaEnMemoria
```

## Estados de un intento

```mermaid
stateDiagram-v2
  [*] --> queued
  queued --> running
  queued --> cancelled: Retirado antes de iniciar
  queued --> interrupted: Reinicio
  running --> completed: Resultado validado y confirmado
  running --> failed: Error clasificado o límite de tiempo
  running --> cancelling: Solicitud de cancelación
  running --> interrupted: Pérdida de sesión
  cancelling --> cancelled: Detención confirmada
  cancelling --> interrupted: Sin confirmación dentro del límite
  completed --> [*]
  failed --> [*]
  cancelled --> [*]
  interrupted --> [*]
```

Al reiniciar la app, todo intento activo (`queued`, `running` o `cancelling`) pasa a `interrupted`; no se repite solo.

## Estados de una ejecución de agente

Una ejecución (`agent_run`) no es un intento: la corre el `Orchestrator` y no tiene etapas de tarea, tiene pasos; las que ve el avatar al delegar desde un chat son efímeras ([protocolo](AGENT_PROTOCOL.md)).

```mermaid
stateDiagram-v2
  [*] --> queued: Chat, schedule, hook o delegación
  queued --> running: Hay lugar entre las simultáneas
  queued --> cancelled: Cancelada antes de empezar
  running --> completed: Respuesta final
  running --> failed: Error, tope de tiempo o tokens, acción repetida
  running --> cancelled: Cancelada, o se canceló quien la delegó
  queued --> failed: La app se cortó (error interrupted)
  completed --> [*]
  failed --> [*]
  cancelled --> [*]
```

Una ejecución no espera permisos: si una acción lo necesita, deja la tarjeta en un chat y sigue ([Aprobaciones](SECURITY_MODEL.md#aprobaciones)). Al abrir la app, lo que había quedado en `queued` o `running` pasa a `failed` con el error `interrupted`.

## Estados de un workflow

```mermaid
stateDiagram-v2
  [*] --> draft: Creado, importado o propuesto
  draft --> approved: La persona aprueba
  approved --> active: Activar
  active --> paused: Pausar
  paused --> active: Reanudar
  approved --> draft: Cambia el contenido
  active --> draft: Cambia el contenido
  paused --> draft: Cambia el contenido
```

Solo `active` se dispara solo. Aprobar la tarjeta del agente, o un chat en Automático, recorre `draft → approved → active` de una vez. Mover pasos en el lienzo no cambia el contenido.

## Estados de un run de workflow

```mermaid
stateDiagram-v2
  [*] --> running
  [*] --> queued: Concurrencia en cola
  [*] --> ignored: No entró por concurrencia o tope
  queued --> running
  queued --> cancelled
  running --> waiting_for_human: Paso human.*
  waiting_for_human --> running: Respuesta o vencimiento
  waiting_for_human --> cancelled
  waiting_for_human --> interrupted: Tras un reinicio no se puede continuar
  running --> completed
  running --> failed: Error o plazo
  running --> cancelled
  running --> interrupted: Se cerró la app
  queued --> interrupted: Se cerró la app
  completed --> [*]
  failed --> [*]
  cancelled --> [*]
  interrupted --> [*]
  ignored --> [*]
```

`failed`, `cancelled` e `interrupted` se pueden reintentar: es un run nuevo que reutiliza lo ya confirmado. Uno en `waiting_for_human` vuelve a esperar al abrir la app, salvo que el workflow haya cambiado o quede un efecto sin confirmar.

## Etapas dentro de `running`

Las etapas no alteran las transiciones de estado; se persisten como eventos `stage_changed`. El contrato define ocho etapas: las cinco del recorrido directo y las tres de la revisión dividida.

```mermaid
stateDiagram-v2
  [*] --> preparing_input
  preparing_input --> sending: Revisión directa
  preparing_input --> planning: Revisión dividida
  sending --> streaming: Primer fragmento
  planning --> delegating: Un grupo por llamada
  delegating --> streaming: Primer fragmento
  streaming --> verifying: Fin de la llamada
  verifying --> repairing: Validación fallida (1 vez por intento)
  repairing --> streaming: Respuesta reparada
  verifying --> delegating: Quedan grupos
  verifying --> consolidating: Reducción de parciales
  consolidating --> streaming: Primer fragmento
  verifying --> [*]: Válido → completed / inválido → failed o advertencias
```

## Secuencia: resumen validado

```mermaid
sequenceDiagram
  actor Usuario
  participant UI as Panel
  participant Svc as ServicioDeTareas
  participant Q as Preparador y validador
  participant DB as SQLite
  participant Run as Ejecutor (proveedor)
  Usuario->>UI: Revisa selección y envía
  UI->>Svc: start_task
  Svc->>DB: Registra tarea, intento y evento queued
  Svc->>Q: Preparar diff (filtrar, numerar, presupuestar)
  Svc->>DB: stage preparing_input → sending
  Svc->>Run: Prompt versionado + entrada delimitada
  Run-->>UI: Fragmentos por Channel (borrador)
  Run-->>Svc: Salida completa
  Svc->>DB: stage verifying
  Svc->>Q: Validar esquema, referencias e idioma
  alt Inválida
    Svc->>DB: stage repairing
    Svc->>Run: Reintento único con errores
    Run-->>Svc: Salida corregida
    Svc->>Q: Validar de nuevo
  end
  Svc->>DB: Resultado + informe + completed (una transacción)
  Svc-->>UI: Evento terminal y referencias resueltas
```

## Secuencia: cancela desde la bandeja

```mermaid
sequenceDiagram
  actor Usuario
  participant UI as Panel y bandeja
  participant Svc as ServicioDeTareas
  participant DB as SQLite
  participant Run as Ejecutor
  Usuario->>UI: Inicia tarea con contenido revisado
  UI->>Svc: start_task
  Svc->>DB: Registra intento y transiciones
  Svc-->>UI: Identificadores y estado
  Svc->>Run: Ejecuta en segundo plano
  Usuario->>UI: Oculta el panel
  Usuario->>UI: Cancela desde la bandeja
  UI->>Svc: cancel_task
  Svc->>DB: Persiste cancelling y evento
  Svc->>Run: Solicita detener
  Run-->>Svc: Confirma detención
  Svc->>DB: Persiste cancelled y evento
  Svc-->>UI: Publica estado terminal
  opt Llega un resultado tardío
    Run-->>Svc: Resultado del intento cancelado
    Note over Svc,DB: Se descarta y el estado no cambia
  end
```

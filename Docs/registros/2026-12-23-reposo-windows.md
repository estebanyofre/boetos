# Consumo en reposo y chat en release, Windows (TK #105)

- Fecha: 2026-12-23. Windows 11 Home 10.0.26300, AMD Ryzen 7 4800H, 32 GB.
- Ejecutable de release con el frontend incluido, datos aislados. Ninguna medición usa el proveedor de la persona.
- Una corrida por caso de reposo, en un equipo en uso: sirven para encontrar consumo, no para fijar un presupuesto.

## Reposo

`scripts/measure-idle.ps1`: tiempo de CPU del árbol de procesos (la app y sus WebView2), como porcentaje de **un** núcleo; memoria: conjunto de trabajo privado.

| Escenario | Espera + muestra | CPU | Memoria |
|---|---|---|---|
| Solo bandeja | 300 + 180 s | 0,2 % | 178 MB |
| Avatar visible, se duerme al empezar la muestra | 300 + 180 s | 1,95 % | 160 MB |
| Avatar dormido, **antes** del arreglo | 345 + 90 s | 1,12 % (su ventana: 0,90 %) | 141 MB |
| Avatar dormido, **después** | 345 + 90 s | 0,26 % (su ventana: 0,00 %) | 153 MB |

**Qué era.** El avatar suena al dormirse y dejaba el `AudioContext` abierto: seguía procesando silencio. Ahora se suspende al terminar la última nota y se reanuda con el próximo sonido. Los 0,2 % que quedan son del host, que incluye el sondeo del puntero.

La memoria varía decenas de MB entre corridas, casi todo en el proceso de GPU: no se le atribuye al cambio.

## Chat

`npm run test:native:chat -- --release`, tres corridas:

| Medida (ms) | Resultado | Hipótesis |
|---|---|---|
| Atajo → campo del chat con foco, p95 de 10 | 72–101 | < 150 |
| Abrir un chat de 200 mensajes | 88–99 | — |
| Subir hasta el primer mensaje: cuadro más lento | 49–62 | 50 |
| Respuesta de 25.000 caracteres: cuadro más lento | 69–83 | 50 |
| La misma, en el chat largo | 56–90 | 50 |

Los mensajes anteriores se suman de a 5 por cuadro. Con el mismo medidor y el ejecutable de depuración: de a 30, 118–139 ms; de a 10, 76–132; de a 5, 49–69.

### Después del TK #121

La respuesta que termina conserva lo ya dibujado en vez de armarse de nuevo. Mismo equipo y comando, cuatro corridas en release sobre `9226cb3`:

| Medida (ms) | Resultado | Hipótesis |
|---|---|---|
| Atajo → campo del chat con foco, p95 de 10 | 52–105 | < 150 |
| Abrir un chat de 200 mensajes | 101–106 | — |
| Subir hasta el primer mensaje: cuadro más lento | 56–70 | 50 |
| Respuesta de 25.000 caracteres: cuadro más lento | 21–42 | 50 |
| La misma, en el chat largo | 42, 48, 49 y 90 | 50 |

Otras dos corridas no terminaron: el atajo no abrió el panel. Había un Escritorio remoto al frente, que probablemente se quedó con las teclas; no se confirmó.

### Equipo lento (TK #125)

Edge sin ventana, host simulado del e2e y CPU limitada a un cuarto; no es la app real. Respuesta de unos 21.000 caracteres; dos corridas después del cambio:

| Medida | Antes | Después |
|---|---|---|
| Chat de 200 mensajes: cuadros de más de 50 ms al responder | 128 de 135 | 0 de 304 y 1 de 315 |
| La misma: cuadro más lento | 194 ms | 49 y 56 ms |
| La misma: JavaScript total | 9,3 s | 0,8 s |
| Subir hasta el primer mensaje: cuadro más lento | 326 ms | 153 y 194 ms |

Solo se analiza y se dibuja lo que cambió de la respuesta, cada mensaje se acomoda por separado (`contain`) y al subir la tanda se ajusta a lo que tarda el equipo. Subir en un equipo así todavía se nota.

**Lo que queda.** Algún cuadro largo ocasional en un chat de 200 mensajes. Sin medir: avatar despierto con la espera del protocolo, panel abierto con una tarea, macOS.

# ADR-0036: Interrumpir hablando

- Estado: Propuesta
- Se decide en: TK #219

## Contexto

Mientras Boetos habla, el micrófono descarta lo que oye para no escucharse. La cancelación de eco
del navegador no cubre la voz del sistema ni asegura nada con parlantes, y no hay mediciones.

## Decisión

- Con la escucha activa, voz sostenida 300 ms encima de la app la hace callar, corta la respuesta
  en curso y lo dicho es el mensaje siguiente, sin repetir la frase de activación. Se guardan hasta
  600 ms de audio previo.
- Se enciende solo si la salida parece un auricular (por su nombre); se puede forzar o apagar. Con
  parlantes se mantiene el comportamiento anterior.
- Solo con los motores de voz del host: el del navegador no da el volumen.
- El mensaje siguiente empieza con lo último que se llegó a oír (aproximado), a la vista.
- La respuesta se lee por frases a medida que llega; el corte se hace en el panel.

## Consecuencias

- Auriculares con un nombre genérico necesitan elegir «Siempre».
- Forzado con parlantes puede interrumpirse solo.
- Leer por frases pide más síntesis (y más llamadas, si el motor es de un proveedor).
- Los tiempos de 300 y 600 ms se eligieron sin medir: se ajustan con las pruebas manuales.

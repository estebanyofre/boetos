# ADR-0014: Claves atadas a su destino y que no se vuelven a ver

- Estado: Aceptada
- Se decide en: TK #100
- Reemplaza: el riesgo aceptado de [ADR-0013](0013-niveles-de-aprobacion.md) sobre la clave del chat. El resto de ese ADR sigue vigente.

## Contexto

La clave del proveedor del chat se enviaba a la dirección configurada en ese momento. En Automático, el agente puede cambiar esa dirección, así que una página o un correo malicioso podía llevarse la clave. Además, la ventana de workflows volvía a mostrar el token del webhook, y un servidor MCP que devolviera su configuración le entregaba su clave al modelo.

La regla que se quiere es simple: el agente nunca accede a una clave y, una vez guardada, tampoco la persona puede volver a verla.

## Opciones

1. **Preguntar siempre** al cambiar la dirección, también en Automático. Descartada: rompe lo que ese nivel promete y una tarjeta aceptada sin leer regala la clave igual.
2. **Guardar el destino en SQLite.** Descartada: queda separado de la clave, y quien cambie la base la redirige.
3. **Guardar el destino en la misma entrada del almacén del sistema que la clave.**

## Decisión

Opción 3.

- **Cada clave del chat vale para un destino:** esquema, host y puerto. Cambiar solo la ruta no la invalida. Con otro destino no se envía; al volver al suyo funciona sin reescribirla. OpenAI, Gemini y Claude responden con un error que lo explica; Ollama y los servidores compatibles pueden no pedir clave, así que se los llama sin ella.
- **Las claves anteriores** se atan una vez, antes de que nada pueda cambiar la configuración: la de la familia en uso, a su dirección; las demás, a la oficial. Una de servidor compatible que no estaba en uso no tiene destino conocido y hay que reescribirla.
- **Ningún comando devuelve una clave guardada.** La interfaz solo sabe si existe y de qué destino es, y permite reemplazarla o borrarla.
- **El token del webhook** lo genera Boetos, así que se muestra una única vez, al generarlo. Sin token generado, la dirección rechaza todo.
- **Lo que devuelve un servidor MCP** pasa por un filtro que tacha los valores de sus propias claves antes de llegar al modelo, a la pantalla o al historial.
- **Las claves de voz** solo se envían a la dirección oficial del motor.

## Consecuencias

- Quien cambie de proxy o de servidor escribe la clave de nuevo.
- Quien pierda el token del webhook genera otro y actualiza el programa que lo usa.
- En Automático, el agente todavía puede cambiar la dirección: las **conversaciones** irían al destino nuevo, sin la clave.
- El filtro reconoce el valor literal. Un servidor MCP recibe su clave para poder trabajar: uno malicioso puede codificarla o enviarla por su cuenta. El token temporal de una sesión OAuth se tacha desde el TK #119.
- El almacén del sistema protege frente a otras cuentas del equipo, no frente a programas que corren con la cuenta de la persona, incluido un servidor MCP local. Por eso conviene instalar solo servidores de confianza.
- Una versión anterior de Boetos no entiende las entradas nuevas: al volver atrás hay que reescribir las claves.

## Validación

Pruebas del destino, la migración y el reemplazo en el almacén en memoria; del webhook sin token; del filtro sobre texto, recursos y sesión OAuth, y de un servidor MCP que repite su propia clave. El e2e comprueba los avisos de Ajustes, el borrado y que el token no reaparece. Falta probar a mano con una clave real.

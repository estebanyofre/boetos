# ADR-0011: Inicio de sesión OAuth en servidores MCP remotos

- Estado: Propuesta
- Se decide en: TK #88

## Contexto

Los servidores MCP oficiales de cuentas personales (el primero, Gmail de Google) piden OAuth. [ADR-0007](0007-agente-ajustes-y-mcp.md) dejó los remotos con un token fijo, que en Google vence en una hora. Google no ofrece registro dinámico de clientes.

## Decisión

- La persona crea su cliente OAuth (tipo escritorio) y carga `CLIENT_ID` y `CLIENT_SECRET` en la tarjeta. Boetos no distribuye un cliente propio.
- Flujo de código con PKCE y vuelta a `127.0.0.1`. El emisor se descubre desde los metadatos del recurso (RFC 9728) y la página de inicio de sesión debe estar en su dominio.
- La sesión (token de renovación y dirección de canje) es un tercer secreto del servidor en el almacén del SO. El token de acceso no se guarda: se pide antes de cada operación.
- El navegador solo se abre cuando la persona aprueba el alta o un `sign_in_mcp_server`. Un workflow con la sesión vencida falla; no abre nada.
- Sin elicitation: con Google se usa `/mcp/v1self`.

## Consecuencias

- Cada operación suma una petición de canje. Se evita guardar tokens de acceso y coordinar su vencimiento.
- No se conserva un token de renovación rotado: un proveedor que rote haría falta iniciar sesión otra vez. Google no rota.
- La persona sigue teniendo un paso en Google Cloud, y los límites de su app OAuth (por ejemplo, el vencimiento a los 7 días en modo de prueba) son de Google.
- Quien aprueba un servidor confía en el emisor que publica: una dirección maliciosa puede pedir un cliente que no es suyo. La tarjeta muestra el dominio del servidor y el navegador, el del inicio de sesión. No se muestra antes en la tarjeta porque averiguarlo es una petición a una dirección que pudo elegir el modelo, y la persona todavía no la aprobó (TK #119).

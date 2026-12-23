# ADR-0010: Usar los modelos de OpenAI con la cuenta de ChatGPT

- Estado: Propuesta
- Se decide en: TK #25; se acepta al cerrarlo con la prueba manual en Windows

## Contexto

Quien paga ChatGPT quiere usar su plan en Boetos sin una API key facturada aparte. La primera implementación de #25 era un OAuth genérico: la persona tenía que registrar una app y pegar client ID, URLs y permisos, y nunca se probó con una plataforma real.

## Opciones

| Opción | A favor | En contra |
|---|---|---|
| **Sign in with ChatGPT con uso del plan** | Vía oficial para apps de código abierto locales; registro dinámico, sin nada que cargar a mano; API pública | En vista previa; no admite tope de tokens de salida ni transcripción |
| Ejecutar `codex app-server` con la sesión de la persona | Sin manejar tokens | Exige instalar Codex y suma sus herramientas cuando solo hace falta el modelo |
| Mantener el OAuth genérico | Sirve para cualquier plataforma | La persona registra la app; no resuelve el caso pedido |

Para Claude no hay equivalente: Anthropic [no permite](https://code.claude.com/docs/en/legal-and-compliance) que otras apps ofrezcan el login de Claude.ai ni guarden sus tokens. Anthropic queda solo con API key.

## Decisión

Familia de proveedor `chat_gpt`, separada de «OpenAI (API)», con [Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source). Se quita el OAuth genérico.

- **Identidad:** registro con `dynamic_agent_client`, PKCE, `state` y `nonce`; el ID token se verifica (RS256 contra las claves publicadas) antes de guardar nada. La firma se comprueba con `aws-lc-rs`, que ya estaba en el árbol por TLS.
- **Inferencia:** `POST /v1/responses` con `store: false` y `stream: true`; solo `response.completed` cuenta como éxito. El token solo viaja a `api.openai.com`.
- **Credenciales:** cada familia usa la suya. La clave que antes compartían todas pasa a la familia que estaba configurada. La sesión de ChatGPT se guarda en partes en el almacén del SO (tope de 2560 bytes por credencial en Windows) con una cabecera que cambia en una sola escritura.
- **Sin cambio de facturación por su cuenta:** ante un límite o un rechazo del plan se informa; nunca se usa una API key.

## Consecuencias

- Boetos tiene que ser de código abierto (decidido el 2026-12-22). Antes de distribuir esta función, el repositorio necesita ser público y tener licencia. Si la app pasa a ser paga o remota, hay que pedir acceso a OpenAI.
- `llm.call` no puede limitar la salida con esta familia: el editor lo avisa y el presupuesto se contrasta solo con el consumo informado.
- La vista previa puede cambiar el protocolo sin aviso.
- Una cuenta a la vez; «Usar otra cuenta» reemplaza la guardada.

## Validación

Pruebas con un servidor de identidad y una Responses API simulados (`cargo test -p boetos-provider -p boetos`) y e2e del panel. Falta la prueba con una cuenta real (ver #25).

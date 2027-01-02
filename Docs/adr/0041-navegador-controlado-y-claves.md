# ADR-0041: Navegador controlado e inicio de sesión

- Estado: Propuesta
- Se decide en: TK #216

## Contexto

Con un inicio de sesión el agente se frena. Darle la clave la llevaría al modelo, al chat y a los
registros, y Boetos no controlaba ningún navegador.

## Decisión

- Microsoft Edge con **perfil propio** (`<datos>/browser-profile`), a la vista, controlado por el
  protocolo de depuración sobre una tubería heredada: no abre puertos. Sin dependencias nuevas.
- Apagado de fábrica; solo en un chat pedido desde la PC, con las mismas restricciones que usar la
  PC. Acciones: abrir, mirar, clic, escribir (nunca contraseñas), iniciar sesión y guardar clave.
- La clave la escribe la persona en una tarjeta y va al almacén del SO, atada al origen exacto
  (solo `https`, o este equipo). Se completa comprobando el origen dentro de la misma página y en
  el mismo paso, sin formularios que envíen a otro origen ni marcos.
- Usarla pide permiso siempre, mostrando sitio y usuario, y no se aprueba desde el teléfono. El
  modelo recibe «completado» o «no completado»; las claves se tachan de todo lo que vuelve.
- Con segundo factor, CAPTCHA o pago el agente no toca la página: lo hace la persona.
- Lo leído es texto ajeno: después, otras escrituras piden permiso aun en Automático.

## Consecuencias

- La página del propio sitio ve la clave, como al escribirla a mano.
- La detección de segundo factor, CAPTCHA y pago reconoce formas comunes, no todas.
- No se importan claves de otros gestores. Solo Windows.
- En Automático los clics en la página no piden permiso; los ve el revisor de riesgos.
- No reemplaza a ADR-0014: la lectura web sigue igual.

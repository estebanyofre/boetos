# ADR-0038: Usar la PC con clic y teclado

- Estado: Propuesta
- Se decide en: TK #207

## Contexto

Muchos programas no tienen integración. Manejarlos por pantalla da al modelo la capacidad más
amplia que tiene Boetos, y lee texto ajeno que puede traer instrucciones.

## Decisión

- Controlador **propio sobre UI Automation** (crate `uiautomation`, Apache-2.0), sin un servicio
  externo. Actúa con los patrones de accesibilidad: no mueve el mouse ni manda teclas.
- Apagado de fábrica y autorizado **por programa**, solo desde el panel. Nunca sobre Boetos,
  gestores de claves, terminales, editores del registro, avisos de Windows, la sesión bloqueada
  ni ventanas de bancos y pagos; nunca en campos de contraseña.
- Solo en un chat, pedido desde la PC: no desde el teléfono (tampoco aprobando), ni con un
  objetivo avanzando solo, ni desde automatizaciones o subagentes.
- Antes de actuar comprueba que ventana y elementos sigan como en la mirada; señala con el avatar
  y espera. Escape, mover el mouse o «Detener» cortan toda la respuesta.
- Lo leído es texto ajeno: tras mirar, cualquier otra escritura pide permiso aun en Automático.
- Cada mirada y acción queda en un registro local que se ve en Ajustes.

No se hacen: clic por coordenadas con captura donde no hay accesibilidad, atajos de teclado ni un
permiso único para una secuencia.

## Consecuencias

- Programas sin accesibilidad no se pueden usar.
- La lista de exclusiones reconoce nombres conocidos: un banco cuya ventana no lo diga solo queda
  protegido porque el navegador tiene que estar autorizado.
- Autorizar un navegador da acceso a todo lo que tenga abierto.

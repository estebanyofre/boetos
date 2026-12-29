# ADR-0021: El teléfono usa el tema elegido en la PC

- Estado: Aceptada
- Se decide en: TK #179
- Amplía: [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)

## Contexto

El tema ([ADR-0006](0006-temas-de-personaje.md)) cambia los colores y el personaje del escritorio. La app del teléfono se veía siempre igual y la persona quiere que siga al que elige en la PC. La lista de pedidos del teléfono es cerrada y ADR-0020 deja fuera los ajustes.

## Decisión

Un pedido más, de **solo lectura**: el tema vigente, con sus colores, su saludo y el dibujo del personaje, ya validados por la PC. El teléfono no lo cambia ni ve los demás temas ni ningún otro ajuste. Lo pide al mostrar la lista y al volver a primer plano, y guarda el último para la pantalla de bloqueo.

No sube el número del protocolo: es un pedido nuevo que una app anterior no hace y que una PC anterior no contesta (la app sigue con sus colores).

## Consecuencias

- Un tema propio de la persona viaja entero (hasta 512 KiB de dibujo) cada vez que se muestra la lista.
- El icono de la app en el teléfono no cambia: Android no deja reemplazarlo con un dibujo recibido.

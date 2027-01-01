# ADR-0039: Descubrir qué automatizar

- Estado: Propuesta
- Se decide en: TK #206

## Contexto

Proponer automatizaciones exige mirar en qué trabaja la persona. Los títulos de ventana y los
textos traen datos propios y de terceros.

## Decisión

- Apagado de fábrica. Anota programa y título de la ventana activa cuando cambian, cada 5 s como
  máximo; los textos visibles solo con un segundo interruptor. Nunca teclas, contraseñas ni
  valores de campos protegidos.
- Excluidos de fábrica los de «Usar la PC» (claves, terminales, bancos, avisos de Windows) y las
  ventanas privadas, más los que agregue la persona.
- Cifrado con DPAPI en la sesión de Windows, 7 días y 2.000 anotaciones como máximo. Se ve, se
  pausa desde la bandeja y se borra. El avatar muestra un ojo mientras observa.
- La detección es local y sin modelo: secuencias de 2 a 5 ventanas repetidas 3 veces y el mismo
  pedido escrito 3 veces en los chats (no en los excluidos de la memoria).
- Aceptar solo **escribe el pedido en el chat**: la persona ve exactamente lo que saldría y decide
  si lo envía. El workflow lo propone el agente y pasa por la validación y la tarjeta de siempre.
- El agente no tiene acceso a lo observado.

## Consecuencias

- DPAPI protege el archivo de otras cuentas, no de programas de la misma sesión.
- La detección es simple: títulos muy cambiantes no se reconocen como el mismo paso.
- Solo Windows. El consumo se midió en el diseño, no en la práctica: falta `measure-idle`.

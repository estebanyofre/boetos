# ADR-0033: Resumen de la mañana

- Estado: Propuesta
- Se decide en: TK #211

## Contexto

Boetos esperaba a que le preguntaran. Un resumen diario necesita juntar cosas de la persona sin
poder actuar sobre ellas.

## Decisión

- Apagado de fábrica y se configura solo en Ajustes: hora, días, fuentes y tope de tokens
  (20.000).
- El anfitrión junta lo local: recordatorios de las próximas 24 h o perdidos, chats con actividad
  del último día (no los excluidos de la memoria), nombres de archivos cambiados en proyectos y
  resultados de automatizaciones y workflows. Correo y calendario quedan para cuando exista #149.
- Se consulta una vez al modelo del chat **sin herramientas**: no puede cambiar ni enviar nada.
  Devuelve hasta 5 tarjetas que citan un ítem; el origen lo pone el anfitrión y una tarjeta sin
  ítem real se descarta.
- Las tarjetas van a un chat fijado, en un bloque `boetos-briefing` que el modelo no puede
  falsificar. Sin ítems o sin tarjetas no se publica ni se avisa.
- «Me sirve» y «No me sirve» guardan el tema (hasta 50) en `<datos>\\briefing.json`; los que no
  sirven se filtran además en el anfitrión. Se ven y se borran en Ajustes.
- Si la PC estaba apagada, se prepara al volver el mismo día. Tras un fallo reintenta a los 30
  minutos.
- Con presentación, pantalla completa o «No molestar» (Windows) no hay aviso; en macOS lo decide
  el sistema.

## Consecuencias

- Los extractos de chats, recordatorios y nombres de archivos viajan al proveedor del chat.
- Lo que digan esos textos puede torcer una tarjeta, no provocar una acción. Quien siga la
  conversación lo hace con el agente y sus aprobaciones de siempre.
- La lectura en voz alta es la del mensaje; no hay pose propia del avatar ni reacciones desde el
  teléfono, que ve las tarjetas.

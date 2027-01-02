# ADR-0032: Objetivos que siguen hasta cumplirse

- Estado: Propuesta
- Se decide en: TK #210

## Contexto

El agente terminaba al agotar sus vueltas o al creer que había terminado, y había que escribir
«seguí».

## Decisión

- Un chat puede tener **un objetivo**: texto, condiciones, comando opcional, modelo comprobador y
  topes (de fábrica 10 vueltas, 30 minutos y 200.000 tokens). Se guarda en `chat_goal`
  (migración 0035).
- Cada vuelta es una respuesta normal del chat, con el mensaje escrito a nombre de la persona y el
  mismo nivel de aprobación y revisor de riesgos.
- Tras cada vuelta se comprueba: con comando (solo chats de proyecto), ejecutándolo; sin comando,
  con una consulta sin herramientas al modelo comprobador (el del chat si no se elige otro).
  Solo un `"met": true` literal cumple.
- **El comando lo escribe la persona en el panel** y eso es su permiso para ejecutarlo tras cada
  vuelta, sin tarjeta. El agente no puede crear ni editar objetivos.
- Se detiene al cumplirse, al llegar a un tope o tras dos comprobaciones sin avance. Queda en
  pausa si la respuesta pide permiso o una respuesta, falla, o la persona lo detiene. Al
  reiniciar, lo activo queda pausado.
- El teléfono puede consultar, retomar, pausar y cancelar (pedido `goal`, amplía la lista de
  [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)); no crea ni edita. Se suma al
  protocolo 5, que todavía no se publicó.

## Consecuencias

- Los topes se miran entre vueltas: la última puede pasarse por lo que ella misma consuma.
- Los tokens de subagentes delegados no entran en el contador del objetivo.
- El comando corre con los permisos de la persona, como cualquier comando del proyecto.
- El avatar muestra «pensando» solo mientras el panel tiene elegido ese chat; no hay avance
  propio en Actividad.
- Las indicaciones del comprobador son nuevas: antes de publicar corresponde la evaluación con
  proveedor real.

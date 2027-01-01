# ADR-0034: Lecciones aprendidas de los chats

- Estado: Propuesta
- Se decide en: TK #212

## Contexto

Boetos solo aprendía de acciones mal armadas, con texto salido del catálogo para no difundir
texto del modelo: una skill queda en todas las conversaciones.

## Decisión

- Además de esas, una **lección** puede salir del modelo, con límites:
  - «Aprender de este chat», o un repaso de chats quietos que la persona enciende (apagado de
    fábrica, tope diario de 20.000 tokens) y solo mira chats con una corrección o un trabajo
    largo.
  - Una consulta **sin herramientas** que ve solo lo que escribió la persona y las lecciones que
    ya hay. Como mucho una, y normalmente ninguna.
  - No se usan chats excluidos de la memoria ni con contenido externo (web, imágenes, capturas,
    otros chats, direcciones en las respuestas).
  - El anfitrión descarta la que parezca traer claves, correos, direcciones o números largos.
  - Queda **pendiente** salvo que la persona elija aprender sin preguntar.
  - Vale para el proyecto del chat o, sin proyecto, para el agente principal.
- El chat muestra «Aprendí…» con el texto completo y «Deshacer», que vuelve a la versión anterior
  o archiva la nueva.
- Las skills guardan sus versiones y se pueden editar. Las aprendidas que no entraron en ningún
  contexto en 60 días se archivan, nunca se borran; las de la persona no se tocan.

## Consecuencias

- Una lección envenenada o equivocada afecta conversaciones futuras; por eso pide aprobación.
- Los filtros reconocen formas comunes de dato sensible, no todas.
- La propuesta de fusionar dos skills parecidas no está: el modelo solo puede mejorar una
  existente usando su nombre.

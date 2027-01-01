# ADR-0037: Lugares y cámara en el teléfono

- Estado: Propuesta
- Se decide en: TK #215

## Contexto

Las fotos ya viajaban al chat (ADR-0028), pero no se podía sacar una. Un recordatorio por lugar
necesita ubicación en segundo plano, un dato que no tiene por qué salir del teléfono.

## Decisión

- La foto se saca con la cámara del sistema desde el compositor, con la vista previa y los topes de
  las adjuntas. El protocolo no cambia.
- Lugares y recordatorios por lugar se crean en la app y se guardan y comprueban **solo en el
  teléfono**: la PC no recibe nada, ni el nombre. Por eso no cambia lo que el teléfono puede pedir
  (ADR-0020) ni el agente puede consultar la ubicación o la cámara.
- Geocercas con la API del sistema (`addProximityAlert`), sin servicios de Google; radio mínimo de
  150 m; se vuelven a registrar al reiniciar o actualizar; se borran al olvidar la PC.
- Los permisos se piden al usarlos; «todo el tiempo» recién al crear un aviso.

## Consecuencias

- El agente no crea recordatorios por lugar desde el chat.
- `addProximityAlert` está en desuso y puede demorar minutos; no se midió la batería.

# ADR-0031: Revisor de riesgos para el nivel Automático

- Estado: Propuesta
- Se decide en: TK #217
- Completa: [ADR-0013](0013-niveles-de-aprobacion.md) y [ADR-0015](0015-cambios-sin-la-persona-delante.md)

## Contexto

En Automático un texto ajeno podía provocar acciones con efectos sin que nadie las mirara. Con
archivos, comandos y teléfono el riesgo creció.

## Decisión

- Toda acción con efectos pedida por un agente en Automático pasa antes por **reglas fijas**
  (`crates/boetos-tasks/src/risk.rs`): seguro, peligroso o dudoso.
- Lo leído de afuera en la misma respuesta (archivos, comandos, herramientas, imágenes) endurece:
  una dirección que vino de ahí y la persona no nombró se frena, y lo que las reglas no conocen
  pasa a dudoso.
- Lo **dudoso** lo mira el modelo del agente en una llamada aparte, sin herramientas, con el
  pedido de la persona y la acción, **sin** el contenido externo. Solo `ALLOW` lo deja pasar:
  error, demora de 15 s u otra respuesta preguntan. Hasta 10 consultas por respuesta; sus
  tokens cuentan en el tope. Viene encendido y la persona lo apaga en Ajustes; el agente no puede.
- Lo frenado se trata como en Manual: tarjeta de una sola vez, con el motivo.
- Al tercer freno seguido el chat vuelve a Semiautomático y lo dice.
- Lo revisado queda en `<datos>\risk-reviews.jsonl` (las últimas 200) y se ve en Ajustes.
- Nunca relaja una aprobación existente.

## Medición

El conjunto grabado (`recorded_risk_cases`, 24 legítimos y 24 peligrosos) da, con reglas solas,
0 frenos de más y ningún peligroso sin frenar. Lo escribió quien escribió las reglas: no mide
ataques nuevos ni al modelo revisor con un proveedor real.

## Consecuencias

- Las reglas reconocen nombres de programas y banderas: un guion propio o un intérprete las
  esquiva y depende del revisor. No es un aislamiento.
- Los pasos de un workflow ya aceptado no se revisan uno por uno.
- Sin revisor con modelo, lo dudoso pasa.

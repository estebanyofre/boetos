# ADR-0029: Buscar con SearXNG y leer páginas públicas

- Estado: Propuesta
- Se decide en: TK #220
- Versión prevista: 1.1.0

## Contexto

El agente necesita consultar la web en un chat, con un destino de búsqueda explícito, límites
de red y fuentes comprobables. Una consulta puede contener datos de la persona; una página
puede contener instrucciones dirigidas al agente.

## Decisión

- `read_page` funciona sin instalación y solo accede a páginas HTTP(S) públicas. Se comprueban
  las direcciones IP de conexión, incluidas las que devuelve DNS y las de cada redirección.
  No se ejecuta JavaScript ni se cargan recursos de la página.
- El servicio de búsqueda de fábrica es **SearXNG propio**, detrás de un puerto intercambiable.
  Arranca apagado: la persona indica la dirección de su instancia en Ajustes → Web y puede
  cambiarla o apagarla ahí. La instancia puede estar en la red local y debe habilitar JSON.
  SearXNG y los motores que configure reciben la consulta, no el historial del chat.
- Ambas acciones son de lectura. En Manual se pide permiso una vez, mostrando el destino exacto.
  Solo se muestran como fuentes verificadas las direcciones finales que leyó el anfitrión.
- Los resultados y las páginas son datos externos; no habilitan acciones por sí solos.

## Alternativas

| Opción | Costos, condiciones de uso y privacidad |
| --- | --- |
| Búsqueda integrada del proveedor del modelo | Depende del modelo, su precio y sus términos. El proveedor también controla qué se busca y qué páginas se leen. |
| API de búsqueda con clave | Suele facturar por consulta y requiere otra cuenta. Su política de retención y redistribución se suma a la del modelo. |
| SearXNG propio | Software libre; la persona paga o mantiene el alojamiento y elige motores. Cada motor conserva sus condiciones; una instancia propia controla el registro de consultas de la instancia, pero no el de sus motores. |
| Instancia pública sin clave o extracción de buscadores | Una instancia ajena ve las consultas y puede limitar o quitar JSON. Extraer resultados del HTML depende de cambios ajenos y puede contravenir las condiciones del buscador. |

## Consecuencias

- El alcance «sin instalar nada» se cumple para leer páginas. Buscar requiere una instancia
  SearXNG elegida por la persona.
- Cambian las indicaciones al agente: la evaluación con proveedor real sigue siendo requisito
  antes de publicar, aparte de las pruebas locales con servicios simulados.

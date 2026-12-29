# ADR-0022: Recordatorios con alarma local en el teléfono

- Estado: Aceptada
- Se decide en: TK #182
- Amplía: [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)

## Contexto

La persona pide «avisame a las 9» y quiere que suene en la PC y en el teléfono. La app del teléfono solo se comunica con la PC mientras está abierta. Alternativas para avisar con la app cerrada: un servicio de avisos de terceros (Firebase), que suma una cuenta y una clave; o mantener la app conectada en segundo plano, con un aviso fijo, más batería y la llave usable sin huella.

## Decisión

La PC guarda los recordatorios y los hace sonar. El teléfono los **copia** con un pedido de solo lectura y programa **alarmas propias** de Android. Los sincroniza al mostrar la lista, al volver a primer plano y después de cada respuesta. Los crea y cancela el agente, con las mismas tarjetas de aprobación que cualquier cambio; el teléfono no tiene un pedido para escribirlos.

No sube el número del protocolo: es un pedido nuevo.

## Consecuencias

- Suena aunque la app esté cerrada, sin internet o con la PC apagada, sin terceros.
- Lo creado o cancelado en la PC llega al teléfono recién cuando se abre la app. El aviso inmediato queda para otra decisión (TK #164).
- El texto queda guardado en el teléfono fuera del bloqueo por huella y puede verse en la pantalla de bloqueo, según los ajustes de Android.
- La PC solo avisa con Boetos abierto; al abrirlo suenan los vencidos hace menos de un día.
- Tras reiniciar el teléfono, las alarmas vuelven recién al desbloquearlo. Una que venció mientras arrancaba aparece unos segundos después y en las pruebas salió sin sonido.

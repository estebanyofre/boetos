# ADR-0028: Imágenes en el chat como archivos por conversación

- Estado: Propuesta
- Se decide en: TK #208

## Contexto

El chat solo aceptaba texto. Para preguntar por una captura o una foto el modelo tiene que
recibir la imagen, que puede traer datos privados (también en sus metadatos) y texto con
instrucciones.

## Decisión

- Cada imagen es un archivo en `<datos>\images\<chat>\`. El mensaje de la persona la nombra con
  un bloque `boetos-images` que escribe el anfitrión; no hay tabla ni migración.
- Solo PNG y JPEG, hasta 4 por mensaje y 3,75 MB cada una. El panel las vuelve a codificar
  (aplica la orientación y las achica a 2048 px) y el anfitrión descarta otra vez los
  metadatos y lo pegado al final.
- **Al modelo se mandan solo las del último mensaje.** Citar una anterior es volver a
  adjuntarla. Las demás quedan mencionadas en el historial.
- Junto a las imágenes va el aviso de que son contenido externo: lo que muestren son datos.
- Antes de enviar se avisa si el modelo no admite imágenes (Ollama lo declara; en las APIs
  oficiales se decide por la familia del modelo) o si no se sabe.
- **El teléfono adjunta fotos en el mismo pedido de envío** (amplía la lista cerrada de
  [ADR-0020](0020-el-telefono-decide-y-usa-los-niveles.md)): hasta 4 y 3 MB en base64 en total,
  con la misma limpieza en la PC. Si el modelo no las admite, la PC rechaza el envío sin
  guardarlo. No cambia `ALPN`: la versión 5 del protocolo todavía no se publicó.
- Se borran con el chat y, con retención, al vencer. No se registran en el log.
- **La captura usa el selector del sistema del propio WebView** (`getDisplayMedia`): la persona
  elige pantalla o ventana y puede recortar en un diálogo que muestra lo que se va a adjuntar.
  Mientras dura, las ventanas de Boetos quedan fuera de las capturas.
- **El agente no captura:** `request_screen` solo deja en el chat una tarjeta con el motivo y
  un botón. La captura existe únicamente si la persona lo toca, también en Automático.

## Alternativas

- **Guardarlas en SQLite:** agranda la base y sus copias sin mejorar nada.
- **Tabla de referencias:** obliga a una migración y a cambiar el mensaje en todo el código; el
  bloque alcanza porque las imágenes nunca se consultan por separado del mensaje.
- **Reenviar todo el historial de imágenes:** cuesta más en cada respuesta.
- **Windows Graphics Capture con selector propio:** es código nativo solo de Windows para lo que
  el WebView ya ofrece con la misma API del sistema.

## Consecuencias

- Una base abierta en una versión anterior muestra el bloque como texto.
- La lista de familias con visión hay que actualizarla cuando cambien los modelos.
- Las imágenes quedan sin cifrar en el directorio de datos.

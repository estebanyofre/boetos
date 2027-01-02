# ADR-0030: Memoria local de chats

- Estado: Propuesta
- Fecha: 2026-12-31
- Alcance: TK #218, versión 1.1.0

## Decisión

Reutilizar FTS5 de #200 con una acción `search_chats`. Para consultas que aluden explícitamente a otro momento o chat, intentar la recuperación antes de pedir la respuesta. Con el modelo activado, combinar vecinos por coseno y coincidencias léxicas, alternando los dos órdenes y deduplicando por mensaje. Entregar hasta cuatro fuentes; la respuesta muestra el chat, el mensaje y su fecha cuando se conoce. La búsqueda personal en el historial conserva todos los chats; la recuperación del agente respeta la exclusión en ambos sentidos.

Para el comienzo de un chat largo, guardar un resumen extractivo local: hasta cinco textos del comienzo y cuatro de los más recientes fuera de la ventana de 40 mensajes, de hasta 280 caracteres cada uno. Se puede abrir desde ese chat. Frente a subir la ventana a 80, preserva el comienzo aun después de 80 mensajes y acota el contenido añadido a 2.536 caracteres más formato; no conserva todo el medio ni interpreta qué es importante. No se hizo una comparación A/B de calidad de respuestas o primer token con ventanas de 40 y 80.

El modelo opcional es [static-similarity-mrl-multilingual-v1-d256-int8](https://huggingface.co/taskyon/static-similarity-mrl-multilingual-v1-d256-int8/tree/f26a61fa26aea89f18126eb7653e827ecda9b86a), Apache-2.0, basado en `sentence-transformers/static-similarity-mrl-multilingual-v1`. El mantenedor decidió descargarlo al activarlo, sin ponerlo en el instalador. La voz local no tiene un descargador de host para reutilizar: whisper.cpp se instala a mano y faster-whisper descarga en su propio proceso. Se reusa reqwest del workspace y las comprobaciones SHA-256 del host. Los artefactos tienen revisión, tamaño y hash fijos:

| Artefacto | Bytes | SHA-256 |
| --- | ---: | --- |
| `tokenizer.json` | 2.563.370 | `11aaf894a4ccf3d95e8830e27c0f8152791fbbff2b988e29a265580b86edd216` |
| `embeddings.int8` | 27.105.024 | `32f254df6910d57dd990a2b86fbfd1b19ddf0841ee26fd9faa5eabb111afecf6` |
| `scales.f32` | 423.516 | `2b42e8dedf1b2b5e45a5cac326ea17d3d9b1e07e12d571f6a09181d73d72c1ee` |

No hace falta ONNX, Python, un servicio ni un motor nativo agregado. El encoder aplica WordPiece, desescala filas, acumula y normaliza; `unicode-normalization` (`(MIT OR Apache-2.0) AND Unicode-3.0`, avisos automáticos de Cargo) cubre la normalización de caracteres de BERT. El encoder es Rust portable y queda en el workspace que CI compila tanto en Windows como en macOS. Ofrece un subconjunto de las reglas de tokenización (minúsculas, sin diacríticos, separadores por puntuación); la prueba de calidad se limita a español e inglés.

El transporte de la descarga solo pide archivos públicos. Resumir, buscar e indexar funciona localmente, también para el teléfono vinculado. Un proveedor de chat fuera de loopback no recibe resúmenes ni coincidencias sin una opción explícita de la persona. No se ofrece un servicio de embeddings de nube. Los resultados son datos no confiables: origen del chat, rol, fecha y señales de contenido externo. Después de una búsqueda de chats con resultados el turno solo redacta texto: las acciones del lote y de la respuesta posterior no se ejecutan. Una búsqueda sin permiso o sin resultados no trajo texto ajeno y no cierra las acciones; una segunda en el mismo turno, sí (TK #280).

## Mediciones y alternativas

Medido el 31/12/2026 en Windows 11 (10.0.26300), Ryzen 7 4800H, Node 24.21.0, con los tres artefactos descargados a un directorio temporal. El ensayo replica WordPiece, suma de vectores y coseno; las cifras de CPU son tiempo de proceso por 5.000 representaciones después de cargar el modelo (sin E/S SQLite). RSS es la diferencia antes y después de leer los pesos y construir el vocabulario, y carga incluye ambas lecturas. Una tanda por candidato; son medidas de la sonda, no del ejecutable Tauri.

| Candidato (todos Apache-2.0) | Descarga con tokenizer | Top 1 ES | Top 1 EN | CPU total | p95 por texto | Carga | Δ RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `T3LS/static-similarity-mrl-multilingual-v1-32d-fp16` | 9,34 MB | 2/4 | 4/4 | 62 ms | 0,018 ms | 56 ms | 26,8 MiB |
| `sentence-transformers/static-similarity-mrl-multilingual-v1` (FP32, 1.024 d) | 436,24 MB | 3/4 | 4/4 | 266 ms | 0,069 ms | 190 ms | 434,3 MiB |
| `taskyon/static-similarity-mrl-multilingual-v1-d256-int8` | 30,09 MB | 4/4 | 4/4 | 172 ms | 0,028 ms | 67 ms | 46,5 MiB |

Corpus de 10 mensajes (8 pertinentes y 2 distractores: regar la huerta, vender una guitarra). Parafraseos: gata adoptada/nombre, copia del pasaporte/ubicación, barco a Uruguay/transporte, horario de remedio de la perra, bicicleta usada para ir al trabajo, dentista/fecha, energía solar en una cabaña y paraguas de repuesto en el auto. Los cuatro negativos fueron dólar, erupción volcánica, contraseña bancaria y membresía de natación. En el modelo elegido el mayor coseno negativo fue 0,166. Con umbral 0,18 entran 7/8 orígenes correctos como primero y 0/4 negativos; queda afuera la gata adoptada (0,170). Volviendo a correr las 12 preguntas con FTS5 y las palabras comunes de la implementación, la etapa por palabras acertó 4/12 (los cuatro negativos) y la combinada acertó 11/12 considerando el primer origen. Antes de retirar palabras de poco significado (`for`, `del`), FTS5 confundía una pregunta sobre el dólar con el mensaje del pasaporte. Es una prueba pequeña, no una promesa de exactitud. FTS sigue recuperando términos concretos aunque no exista modelo.

La cota provisional de búsqueda antes del primer texto es 35 ms: se eligió muy por encima del costo de una representación medida para dejar margen al índice y al disco sin esperar al modelo. Cada resumen tiene también una cota de espera de 35 ms; los dos pueden sumar hasta 70 ms de espera programada en un chat largo que pregunta por el pasado. El escaneo semántico corta por tiempo, por lo que un historial enorme o almacenamiento ocupado puede devolver menos resultados. El índice se completa por tandas cuando no hay respuestas en curso.

Sonda nativa en Windows, ejecutable debug, artefactos ya en la caché y proveedor simulado en loopback. Sobre el mismo caso en inglés, cinco envíos por modo: mediana 70,9 ms y máximo 155,9 ms hasta el primer texto con FTS; mediana 35,0 ms y máximo 53,5 ms con el modelo y el origen recuperado en la primera llamada. Son tiempos observados en ese orden, con distintas rutas de respuesta y cachés calientes; no aíslan el costo de la memoria. El proceso Boetos (sin WebView2) pasó de 58,8 a 91,9 MiB de conjunto de trabajo y de 13,0 a 51,9 MiB privados después de cargar e indexar los mensajes. En los cinco segundos siguientes consumió 16 ms de CPU, aproximadamente 0,3 % de un núcleo. No se midió la latencia perceptiva ni el p95 del índice a gran escala, no se aislaron los costos de carga e indexación, y no se probó macOS.

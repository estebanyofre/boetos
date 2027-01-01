# ADR-0035: Componentes declarativos en el chat

- Estado: Propuesta
- Se decide en: TK #213

## Contexto

Comparar opciones o ajustar un cálculo en texto y tablas fijas es incómodo. Mostrar HTML del
modelo daría gráficos libres a cambio de ejecutar contenido no confiable dentro del panel.

## Decisión

- El agente escribe un bloque `boetos-widget` con **datos** (JSON): gráfico de barras, líneas o
  torta, tabla ordenable, fichas de comparación o formulario. Boetos lo dibuja con sus propios
  componentes. No hay HTML, scripts, direcciones ni imágenes del modelo.
- Topes en `src/shared/widgets.ts` (20.000 caracteres, 24 categorías, 4 series, 100 filas) y 4
  componentes por mensaje. Lo inválido o excedido se muestra como texto con un aviso.
- Todo componente va en un marco rotulado «Contenido del agente»: no se confunde con una tarjeta
  de aprobación ni puede aprobar nada.
- Un botón solo **deja escrito** un mensaje; lo envía la persona.
- Se ve también en el teléfono; al copiar, exportar o leer en voz alta queda como texto.
- El HTML libre en un marco aislado no se hace.

## Consecuencias

- Solo se puede lo que estos cuatro tipos expresan.
- Los números y textos los pone el modelo: pueden estar mal aunque se vean prolijos.
- Suma indicaciones al agente: antes de publicar corresponde la evaluación con proveedor real.

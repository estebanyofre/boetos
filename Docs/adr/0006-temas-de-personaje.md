# ADR-0006: Temas de personaje como carpetas de datos

- Estado: Aceptada
- Se decide en: TK #31

## Contexto

La app tenía un único personaje con colores fijos en el SVG, en el CSS del avatar y en el del panel. Se quieren varios asistentes elegibles, cada uno con su paleta, su efecto de inicio y su sonido, y que la persona pueda agregar, editar y borrar personajes sin recompilar ni arriesgar el programa.

## Opciones

1. **Código por personaje** (un componente Svelte cada uno): máxima libertad, pero cada personaje nuevo exige compilar y un tema de terceros ejecutaría código.
2. **PNG con transformaciones genéricas**: fácil de agregar, pero las poses quedan limitadas a saltar, inclinar y escalar.
3. **Carpeta de datos con `theme.json` + `character.svg`** que cumple un contrato de clases: las poses reutilizan las animaciones existentes y un tema no contiene código.

## Decisión

Opción 3. Un tema es `<id>/theme.json` (nombre y saludo por idioma, paleta, VFX de aparecer y desaparecer, tono del sonido, silueta clicable opcional) y `<id>/character.svg`. Hay temas integrados, empaquetados en el binario (`src-tauri/themes/`), que no se pueden borrar, y temas de la persona en `<datos>\themes\`. El tema por defecto se guarda en `<datos>\theme.default`; si desaparece, rige el integrado `boetos-robot`.

- **Sin código de terceros.** Los efectos son un conjunto fijo (`ring`, `burst`, `bubbles`, `glitch`, `fade`) parametrizado por color, partículas y duración; el sonido, por un multiplicador de tono y una forma de onda.
- **El host valida y rechaza, no reescribe.** El SVG con `<script>`, atributos `on*`, `foreignObject`, `<image>`, `data:` o referencias externas se rechaza entero; también el que no tenga `viewBox` o un elemento `.body-rig`. Límites: manifiesto 16 KiB, SVG 512 KiB, 50 temas, ids `[a-z0-9-]{1,40}`. Un tema inválido se omite con un aviso y no impide arrancar.
- **Contrato del dibujo.** Las clases `.body-rig`, `.left-arm`, `.right-arm`, `.head`, `.eyes`, `.typing`, `.stars`, `.dust`, `.gear`, `.clock`, `.waves` y `.sleep` son las que animan las poses; `data-eyes` y `data-pose` muestran partes según la expresión o la pose.
- El robot teal integrado sigue dibujándose en Svelte (`Robot.svelte`), con sus poses por estado. *(Actualización #33: los demás integrados traen su `character.svg` y se validan igual.)*

## Consecuencias

- Agregar un personaje es soltar una carpeta; no hay que compilar. Cambiar de tema aplica en vivo (`theme_changed`).
- Los colores del panel pasaron de literales a variables CSS (`--base`, `--surface`, `--aqua`, …); un color nuevo en el CSS debe usar variables, o no seguirá al tema.
- Un SVG puede ser costoso de pintar: el tope de tamaño es la única defensa de rendimiento por ahora.
- No hay firma ni distribución de temas; instalar uno es copiar una carpeta, igual que cualquier archivo de la persona.

## Cómo se validará

Pruebas de `src-tauri/src/themes.rs` (esquema, rechazo de SVG peligroso, tema roto omitido, borrado y respaldo del tema por defecto) y el e2e de frontend con IPC simulado (cambio de colores en vivo, borrado con confirmación, otro dibujo, silueta y VFX en el avatar). Falta la prueba nativa en Windows y macOS.
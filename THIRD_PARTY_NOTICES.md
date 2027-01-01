# Avisos de terceros

El código propio de Boetos usa la licencia [MIT](LICENSE). Lo que sigue pertenece a sus autores y conserva su propia licencia.

## Skills copiadas en `.agents/skills/`

Son instrucciones para agentes de código, no forman parte de la app. El commit de origen de cada una está en `skills-lock.json`.

| Skill | Origen | Licencia | Aviso |
|---|---|---|---|
| `accessibility` | [addyosmani/web-quality-skills](https://github.com/addyosmani/web-quality-skills) | MIT | Copyright (c) 2026 Addy Osmani |
| `animate`, `animation-performance`, `emil-design-eng`, `interrupt-ui` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | MIT | Copyright (c) 2026 Emil Kowalski |
| `better-icons` | [better-auth/better-icons](https://github.com/better-auth/better-icons) | MIT | Copyright (c) 2026 Better Auth Inc. |
| `frontend-design` | [anthropics/skills](https://github.com/anthropics/skills) | Apache-2.0 | Texto completo en [LICENSE.txt](.agents/skills/frontend-design/LICENSE.txt) |
| `rive` | [rive-app/skills](https://github.com/rive-app/skills) | MIT | Copyright (c) 2026 Rive, Inc. |
| `rust-async-patterns` | [wshobson/agents](https://github.com/wshobson/agents) | MIT | Copyright (c) 2024 Seth Hobson |
| `rust-best-practices` | [apollographql/skills](https://github.com/apollographql/skills) | MIT | Copyright (c) 2024 Apollo Graph, Inc. |
| `rust-testing` | [affaan-m/ECC](https://github.com/affaan-m/ECC) | MIT | Copyright (c) 2026 Affaan Mustafa |
| `svelte-code-writer` | [sveltejs/ai-tools](https://github.com/sveltejs/ai-tools) | MIT | Copyright (c) 2026 [Svelte Contributors](https://github.com/sveltejs/ai-tools/graphs/contributors) |
| `tauri-v2` | [nodnarbnitram/claude-code-extensions](https://github.com/nodnarbnitram/claude-code-extensions) | MIT | Copyright (c) 2025 Brandon Martin |
| `typescript-best-practices` | [backnotprop/pstack](https://github.com/backnotprop/pstack) | MIT | Copyright (c) 2026 Lauren Tan |
| `web-design-guidelines` | [vercel-labs/agent-skills](https://github.com/vercel-labs/agent-skills) | MIT | Declarada en su README; el repositorio no publica un aviso de copyright |

Las que indican MIT se distribuyen con este permiso:

```text
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Dependencias de la app

No están copiadas en el repositorio: se descargan según `package-lock.json` y `Cargo.lock`. La mayoría usa licencias permisivas (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode). Estas piden, además, ofrecer el código fuente de sus propios archivos, y se usan sin modificar:

| Componente | Licencia | Código fuente |
|---|---|---|
| `elkjs` | EPL-2.0 (o GPL-3.0-or-later) | [kieler/elkjs](https://github.com/kieler/elkjs) |
| `cssparser`, `cssparser-macros`, `dtoa-short`, `option-ext`, `selectors` | MPL-2.0 | [crates.io](https://crates.io), con el nombre de cada paquete |

Los instaladores de Windows y el APK de Android (en `assets/`) incluyen `THIRD_PARTY_LICENSES.txt`, con el texto de la licencia de cada componente que viaja en la app. Lo genera [third-party-licenses.mjs](scripts/third-party-licenses.mjs) al empaquetar; los componentes que no figuran como paquete (iconos, WebView2, biblioteca estándar de Rust, bibliotecas de Android) se agregan ahí a mano.

El modelo opcional de memoria de chats, [static-similarity-mrl-multilingual-v1-d256-int8](https://huggingface.co/taskyon/static-similarity-mrl-multilingual-v1-d256-int8), usa Apache-2.0. Sus pesos se descargan al activarlo; no se empaquetan en el instalador ni en Android.

## Arte

El [arte conceptual de los personajes](Docs/assets/personajes-concepto.png) se generó con IA; no quedó registrada la herramienta.

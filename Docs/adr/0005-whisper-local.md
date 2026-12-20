# ADR-0005: Reconocimiento de voz local con whisper.cpp como proceso aparte

- Estado: Aceptada
- Se decide en: TK #1, voz

## Contexto

Hace falta reconocer voz sin enviar audio a la nube. Opciones evaluadas: whisper.cpp y faster-whisper.

## Opciones

1. **faster-whisper** (CTranslate2, Python): rápido en CPU con int8 y buena precisión, pero exige un runtime de Python (o empaquetarlo con PyInstaller), dependencias nativas de CTranslate2 y cientos de MB más en el instalador. No encaja con un binario de escritorio de Rust.
2. **whisper.cpp enlazado** (`whisper-rs`): sin procesos extra, pero compila C++ con CMake en cada build, agranda el binario y un fallo nativo tira abajo la app.
3. **whisper.cpp como proceso aparte** (`whisper-server`, binarios oficiales para Windows, Linux y macOS): sin Python, sin compilar C++, aislado de la app, con versiones CPU y GPU (CUDA, Vulkan, OpenCL) y modelos GGML desde 75 MB (tiny) hasta 3 GB (large).

## Decisión

Opción 3. El motor `whisper-local` de `boetos-voice` habla HTTP por loopback con `whisper-server` (`POST /inference`, WAV, JSON `{"text"}`). El host lo lanza en un puerto libre de `127.0.0.1` cuando se usa, espera a que cargue el modelo, lo relanza si cambia la configuración o muere y lo mata al cerrar la app. El motor rechaza URLs que no sean de esta máquina. La persona indica dónde están el programa y el modelo; la app todavía no los descarga.

Faster-whisper también quedó implementado (motor `faster-whisper`): un script Python incluido en la app expone el mismo protocolo `/inference` sobre loopback y reutiliza el cliente y el ciclo de vida de whisper.cpp. Corre en CPU (`int8`); la GPU se descartó por defecto porque exige CUDA/cuBLAS instalados.

## Consecuencias

- El audio se convierte a WAV mono de 16 kHz en el panel (el servidor no decodifica WebM/Opus); sirve también a OpenAI y Gemini.
- Con modelos chicos la precisión es limitada (probado: `tiny` entiende el inglés pero falla con nombres propios); se recomienda `base` o `small`.
- Pendiente: descarga guiada de binario y modelo, y mediciones de latencia por modelo.

## Cómo se validó

Prueba real (`--ignored`) que lanza el `whisper-server` oficial, carga `ggml-tiny` y transcribe una grabación sintetizada, además de pruebas del motor con un servidor falso.

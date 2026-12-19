# ADR-0004: Componentes externos detrás de puertas intercambiables (strategy)

- Estado: Aceptada
- Se decide en: TK #1, voz

## Contexto

La voz (reconocer y sintetizar) puede venir del sistema operativo o de la nube (OpenAI, Gemini, otros), y la persona quiere cambiar de motor sin tocar el resto de la app. Lo mismo pasa con proveedores de modelos, herramientas de terminal y, a futuro, conectores.

## Opciones

1. Un `match` por proveedor repartido por el código que lo usa.
2. Un trait por capacidad, con una implementación por motor y un registro que las elige por identificador (strategy + registry).
3. Plugins dinámicos cargados en ejecución.

## Decisión

Opción 2. Cada capacidad externa se expresa como un trait asíncrono en un crate sin dependencias de Tauri ni SQLite (`boetos-voice`: `SpeechToText`, `TextToSpeech`; `boetos-provider`: `ModelProvider`). Cada motor es una implementación más una fábrica `fn(&EngineSettings) -> Result<Arc<dyn …>, Error>` registrada en un `VoiceRegistry` con su metadatos. El host elige el motor por configuración, resuelve las credenciales desde el almacén del SO y registra los motores que dependen del sistema (síntesis nativa). Registrar un id ya existente reemplaza el motor.

Agregar un motor es: implementar el trait, escribir su fábrica y registrarla. No se toca a quien lo consume ni la interfaz, que lista los motores que informa el registro.

## Consecuencias

- Los motores se prueban con un servidor local falso, sin red ni claves.
- Los errores se reducen a códigos estables (`VoiceError::code`) que el host traduce.
- Un resultado puede ser audio para reproducir o «dicho por el sistema» (`Speech`), lo que permite motores nativos que hablan directamente.
- Opción 3 queda descartada por ahora: una API de plugins estable es costosa y no hay terceros que la necesiten.

## Cómo se validará

Pruebas de `boetos-voice` (intercambio de motor por id, validación de configuración, mapeo de errores, cancelación) y la prueba real con micrófono y claves en la app instalada.

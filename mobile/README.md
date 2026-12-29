# Boetos en el teléfono

App Android que se vincula con la PC por QR y conversa con el agente ([ADR-0018](../Docs/adr/0018-acceso-desde-el-celular.md)). Es un proyecto aparte, con su `package.json` y su `Cargo.lock`: no entra en las compilaciones de escritorio. iOS no se compila ni se probó.

## Requisitos

- JDK 17, Android SDK y NDK, con `JAVA_HOME`, `ANDROID_HOME` y `NDK_HOME` definidas.
- `rustup target add aarch64-linux-android` (desde la raíz del repo, para el toolchain fijado).
- Un teléfono con Android 11 o más nuevo, con bloqueo de pantalla.

## Comandos

Desde `mobile/`:

```powershell
npm ci
npm test
npm run tauri android build -- --debug --apk --target aarch64
adb install -r src-tauri\gen\android\app\build\outputs\apk\universal\debug\app-universal-debug.apk
```

El APK es de desarrollo, firmado con la llave de depuración de esta máquina. Si pesa cientos de MB, borrá `src-tauri\gen\android\app\build\outputs` y volvé a compilar: el empaquetado incremental deja espacio muerto.

## Qué hay en cada lado

| Archivo | Rol |
|---|---|
| `src/` | Pantallas (Svelte). `state.ts` es el estado de la conversación, sin DOM |
| `src-tauri/src/lib.rs` | Comandos sobre el `Client` de `boetos-remote` |
| `src-tauri/gen/android/.../VaultPlugin.kt` | Huella o PIN y la llave cifrada con Android Keystore |

La llave privada del teléfono solo pasa por Rust: la parte web no la recibe. La app vuelve a pedir huella o PIN tras un minuto en segundo plano.

Los mensajes se interpretan y el Markdown se dibuja con el código del escritorio (`../src/shared`), así que antes de compilar la app hay que tener `npm ci` hecho también en la raíz.

## Voz

El dictado y la lectura en voz alta usan los motores del teléfono (`VoicePlugin.kt`): el audio no pasa por la PC ni usa su proveedor. El reconocedor de Android puede mandar el audio a su fabricante (en general Google), según su configuración. No hay escucha con palabra de activación.

# Boetos en el teléfono

App Android que se vincula con la PC por QR y conversa con el agente. Su arquitectura y cómo trabaja con él están en [La app del teléfono](../Docs/MOBILE.md); acá, cómo compilarla. Es un proyecto aparte, con su `package.json` y su `Cargo.lock`: no entra en las compilaciones de escritorio. iOS no se compila ni se probó.

## Requisitos

- JDK 17, Android SDK y NDK, con `JAVA_HOME`, `ANDROID_HOME` y `NDK_HOME` definidas.
- `rustup target add aarch64-linux-android` (desde la raíz del repo, para el toolchain fijado).
- Un teléfono con Android 11 o más nuevo, con bloqueo de pantalla.

## Generar e instalar el APK

Desde la raíz del repo:

```powershell
pwsh -File scripts\build-apk.ps1     # deja el APK y su SHA-256 en installer\
pwsh -File scripts\install-apk.ps1   # lo instala en el teléfono conectado por USB y lo abre
```

El primero no necesita el teléfono; instala las dependencias de npm si faltan y busca el JDK, el SDK y el NDK en `C:\Android` si las variables no están definidas. El segundo usa el APK más nuevo de `installer\` (`-Apk` elige otro y `-Serial`, el teléfono).

El APK es de desarrollo, firmado con la llave de depuración de esta máquina: uno compilado en otra no se instala encima, tampoco sobre el publicado. Incluye los avisos de licencias de terceros, y el script falla si quedan rutas de la carpeta personal. Las pruebas de la app son `npm test` en `mobile/`.

## Probarla con la PC

1. En la PC, compilá y abrí Boetos desde este código (o instalá la misma versión publicada, desde la 1.0.4).
2. **Ajustes › Celulares:** activá el acceso y tocá «Vincular un celular».
3. En la app, escaneá el QR y confirmá en la PC si el código de 6 dígitos coincide.

Con `BOETOS_DATA_DIR` la PC usa otra llave y otra lista de teléfonos, así que hay que vincular de nuevo.

## Prueba en el teléfono

Con la PC y la app compiladas desde el mismo código:

1. Con Wi-Fi: abrí la app. Debajo de la lista aparece «Conexión directa» o «Conexión por relay» (puede cambiar a directa a los pocos segundos).
2. Apagá el Wi-Fi, tocá «actualizar» y mandá un mensaje con datos móviles. Anotá la ruta que dice.
3. En la PC, `<datos>\logs\boetos.log` tiene la misma información: `acceso remoto: teléfono 1a2b3c4d conectado, ruta por relay`.
4. Cancelá una respuesta en curso con el botón de detener.
5. En la PC, **Ajustes › Celulares › Olvidar**. Al tocar «actualizar», la app tiene que volver a la pantalla del QR y decir que la computadora ya no reconoce el teléfono.
6. Vinculá de nuevo con un QR.

## Qué hay en cada lado

| Archivo | Rol |
|---|---|
| `src/` | Pantallas (Svelte). `state.ts` es el estado de la conversación, sin DOM |
| `src-tauri/gen/android/.../res` | Icono de la app: capas vectoriales (`drawable/ic_launcher_*`), sin PNG |
| `src-tauri/src/lib.rs` | Comandos sobre el `Client` de `boetos-remote` |
| `src-tauri/gen/android/.../VaultPlugin.kt` | Huella o PIN y la llave cifrada con Android Keystore |
| `src-tauri/gen/android/.../VoicePlugin.kt` | Dictado y lectura con los motores del teléfono |

La llave privada del teléfono solo pasa por Rust: la parte web no la recibe. La app vuelve a pedir huella o PIN tras un minuto en segundo plano.

Los mensajes se interpretan y el Markdown se dibuja con el código del escritorio (`../src/shared`), así que antes de compilar la app hay que tener `npm ci` hecho también en la raíz.

## Qué puede hacer

- Chats agrupados por proyecto; abre chats nuevos de un proyecto con su botón `+`.
- En el chat, las fichas debajo del título cambian el nivel de aprobación y el proyecto. Un chat nuevo se crea en la PC con el primer mensaje.
- Las tarjetas de acciones y de herramientas se aprueban o rechazan con los botones de la tarjeta. Las demás se deciden en la PC.
- Usa el tema elegido en la PC (colores, saludo y personaje).
- Programa como alarmas propias los recordatorios pendientes de la PC.
- La barra de escritura tiene una sola acción: dictar (sin texto), enviar (con texto) o detener (mientras responde). El icono de voz del encabezado alterna entre nada, leer las respuestas y manos libres.

## Voz

El dictado y la lectura en voz alta usan los motores del teléfono (`VoicePlugin.kt`): el audio no pasa por la PC ni usa su proveedor. El reconocedor de Android puede mandar el audio a su fabricante (en general Google), según su configuración. No hay escucha con palabra de activación.

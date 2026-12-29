# Genera el APK de desarrollo de la app Android (mobile/README.md) y lo deja en installer/ con su
# SHA-256. No necesita el teléfono. Falla si falta una herramienta, la compilación no termina o el
# APK queda con rutas de la carpeta personal o sin los avisos de licencias.
#
# Uso: pwsh -File scripts\build-apk.ps1
# JAVA_HOME, ANDROID_HOME y NDK_HOME se toman del entorno; si faltan, se buscan en C:\Android.

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$mobile = Join-Path $root 'mobile'

function Invoke-Step([string]$What, [scriptblock]$Command) {
    Write-Host "==> $What"
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Falló: $What (código $LASTEXITCODE)." }
}

if (-not $env:JAVA_HOME) { $env:JAVA_HOME = 'C:\Android\jdk' }
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = 'C:\Android\Sdk' }
if (-not $env:NDK_HOME) {
    $ndk = Get-ChildItem (Join-Path $env:ANDROID_HOME 'ndk') -Directory -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Name } | Select-Object -Last 1
    if ($ndk) { $env:NDK_HOME = $ndk.FullName }
}
foreach ($name in 'JAVA_HOME', 'ANDROID_HOME', 'NDK_HOME') {
    $value = [Environment]::GetEnvironmentVariable($name)
    if (-not $value -or -not (Test-Path $value)) {
        throw "No se encontró $name. Instalá lo que pide mobile\README.md y definí la variable."
    }
    Write-Host "$name = $value"
}

# La app usa el código de src/shared, así que la raíz también necesita sus dependencias.
foreach ($dir in $root, $mobile) {
    if (-not (Test-Path (Join-Path $dir 'node_modules'))) {
        Push-Location $dir
        try { Invoke-Step "npm ci en $dir" { npm ci } } finally { Pop-Location }
    }
}

$outputs = Join-Path $mobile 'src-tauri\gen\android\app\build\outputs'
# El empaquetado incremental deja espacio muerto y el APK crece a cientos de MB.
if (Test-Path $outputs) { Remove-Item $outputs -Recurse -Force }

$assets = Join-Path $mobile 'src-tauri\gen\android\app\src\main\assets'
New-Item -ItemType Directory -Force $assets | Out-Null
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $assets 'LICENSE.txt') -Force
Invoke-Step 'avisos de licencias de terceros' {
    node (Join-Path $PSScriptRoot 'third-party-licenses.mjs') (Join-Path $assets 'THIRD_PARTY_LICENSES.txt') android
}

# Rust graba en la biblioteca las rutas de compilación, con el nombre de usuario de quien compila.
# Si coinciden varios prefijos vale el último: van del más general al más específico.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousCflags = $env:CFLAGS_aarch64_linux_android
$flags = @("$env:RUSTFLAGS" -split ' ' | Where-Object { $_ }) + @(
    "--remap-path-prefix=$HOME=home"
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$root=boetos"
)

Push-Location $mobile
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    # Lo mismo para las dependencias en C.
    $env:CFLAGS_aarch64_linux_android = "$previousCflags -ffile-prefix-map=$HOME=home".Trim()
    Invoke-Step 'compilar el APK (puede tardar varios minutos la primera vez)' {
        npm run tauri android build -- --debug --apk --target aarch64
    }
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:CFLAGS_aarch64_linux_android = $previousCflags
    Pop-Location
}

$built = Join-Path $outputs 'apk\universal\debug\app-universal-debug.apk'
if (-not (Test-Path $built)) { throw "La compilación terminó sin dejar $built." }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($built)
try {
    foreach ($notice in 'LICENSE.txt', 'THIRD_PARTY_LICENSES.txt') {
        if (-not $zip.GetEntry("assets/$notice")) { throw "El APK no incluye $notice." }
    }
    foreach ($entry in $zip.Entries | Where-Object Name -like '*.so') {
        $buffer = [IO.MemoryStream]::new()
        $stream = $entry.Open()
        try { $stream.CopyTo($buffer) } finally { $stream.Dispose() }
        $text = [Text.Encoding]::Latin1.GetString($buffer.ToArray())
        if ($text.Contains($HOME) -or $text.Contains($HOME.Replace('\', '/'))) {
            throw "$($entry.Name) contiene rutas de ${HOME}: no publiques este APK."
        }
    }
}
finally { $zip.Dispose() }

$version = (Get-Content -Raw (Join-Path $mobile 'src-tauri\tauri.conf.json') | ConvertFrom-Json).version
$installer = Join-Path $root 'installer'
New-Item -ItemType Directory -Force $installer | Out-Null
$apk = Join-Path $installer "Boetos_${version}_android-arm64-debug.apk"
Copy-Item $built $apk -Force
$hash = (Get-FileHash $apk -Algorithm SHA256).Hash.ToLower()
# Con LF: `sha256sum --check` toma un CR final como parte del nombre.
"$hash  $(Split-Path $apk -Leaf)`n" | Set-Content "$apk.sha256" -Encoding ascii -NoNewline

Write-Host ''
Write-Host "APK:     $apk ($([math]::Round((Get-Item $apk).Length / 1MB, 1)) MB)"
Write-Host "SHA-256: $hash"
Write-Host 'Para instalarlo: pwsh -File scripts\install-apk.ps1'

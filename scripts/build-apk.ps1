# Genera el APK de desarrollo de la app Android (mobile/README.md) y lo deja en installer/ con su
# SHA-256. No necesita el teléfono. Falla si falta una herramienta o la compilación no termina.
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

Push-Location $mobile
try {
    Invoke-Step 'compilar el APK (puede tardar varios minutos la primera vez)' {
        npm run tauri android build -- --debug --apk --target aarch64
    }
}
finally { Pop-Location }

$built = Join-Path $outputs 'apk\universal\debug\app-universal-debug.apk'
if (-not (Test-Path $built)) { throw "La compilación terminó sin dejar $built." }

$version = (Get-Content -Raw (Join-Path $mobile 'src-tauri\tauri.conf.json') | ConvertFrom-Json).version
$installer = Join-Path $root 'installer'
New-Item -ItemType Directory -Force $installer | Out-Null
$apk = Join-Path $installer "Boetos_${version}_android-arm64-debug.apk"
Copy-Item $built $apk -Force
$hash = (Get-FileHash $apk -Algorithm SHA256).Hash.ToLower()
"$hash  $(Split-Path $apk -Leaf)" | Set-Content "$apk.sha256" -Encoding ascii

Write-Host ''
Write-Host "APK:     $apk ($([math]::Round((Get-Item $apk).Length / 1MB, 1)) MB)"
Write-Host "SHA-256: $hash"
Write-Host 'Para instalarlo: pwsh -File scripts\install-apk.ps1'

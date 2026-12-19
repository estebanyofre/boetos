<#
.SYNOPSIS
    Genera el instalador MSI de Boetos (Windows).

.DESCRIPTION
    Compila el frontend, empaqueta la app con Tauri (WiX) y deja el .msi en `installer/` junto
    con su suma SHA-256. Tauri descarga WiX Toolset v3 la primera vez, así que necesita red.
    No instala ni modifica nada en el sistema: solo compila y copia el resultado.

    Respeta CARGO_TARGET_DIR si está definida (útil cuando el disco del proyecto se llena).

.PARAMETER SkipFrontend
    Reutiliza `dist/` ya compilado en lugar de volver a correr `npm run build`.

.PARAMETER OutDir
    Carpeta donde se copia el instalador (por defecto `installer/` en la raíz del repo).

.EXAMPLE
    pwsh -File scripts\build-installer.ps1
#>
param(
    [switch] $SkipFrontend,
    [string] $OutDir
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $root 'installer' }

function Require-Tool([string] $Name, [string] $Hint) {
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) { throw "Falta '$Name'. $Hint" }
}

if ($env:OS -ne 'Windows_NT') { throw 'El instalador MSI solo se genera en Windows.' }
Require-Tool node 'Instalá Node (versión de .node-version).'
Require-Tool npm 'Viene con Node.'
Require-Tool cargo 'Instalá Rust con rustup (versión de rust-toolchain.toml).'

Push-Location $root
try {
    if (-not (Test-Path (Join-Path $root 'node_modules'))) {
        Write-Host '== npm ci' -ForegroundColor Cyan
        npm ci
        if ($LASTEXITCODE -ne 0) { throw 'npm ci falló.' }
    }

    if (-not $SkipFrontend -or -not (Test-Path (Join-Path $root 'dist'))) {
        Write-Host '== Frontend (npm run build)' -ForegroundColor Cyan
        npm run build
        if ($LASTEXITCODE -ne 0) { throw 'El frontend no compiló.' }
    }

    Write-Host '== Empaquetado MSI (tauri build --bundles msi)' -ForegroundColor Cyan
    npm run tauri -- build --bundles msi
    if ($LASTEXITCODE -ne 0) { throw 'tauri build falló.' }

    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $msi = Get-ChildItem -Path (Join-Path $target 'release\bundle\msi') -Filter '*.msi' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $msi) { throw "No se encontró el .msi en $target\release\bundle\msi." }

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $copy = Join-Path $OutDir $msi.Name
    Copy-Item -LiteralPath $msi.FullName -Destination $copy -Force
    $hash = (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash
    "$hash  $($msi.Name)" | Set-Content -LiteralPath "$copy.sha256" -Encoding ascii

    Write-Host ''
    Write-Host "Instalador: $copy" -ForegroundColor Green
    Write-Host ("Tamaño:     {0:N1} MiB" -f ($msi.Length / 1MB))
    Write-Host "SHA-256:    $hash"
    Write-Host 'Para instalar: doble clic al .msi, o `msiexec /i "<ruta>"`.'
}
finally {
    Pop-Location
}
